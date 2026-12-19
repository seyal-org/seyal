//! Completion tests for partially implemented core rows (CORE/MUX/ACT).
mod common;

use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn rt() -> Arc<Runtime> {
    Runtime::new()
}
fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn code(r: &Arc<Runtime>, m: &str, p: Value) -> String {
    r.call(m, p).expect_err(m).code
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
fn wait_text(r: &Arc<Runtime>, s: &str, text: &str) {
    let w = ok(
        r,
        "session.wait",
        json!({"session": s, "contains": text, "timeout_ms": 15000}),
    );
    assert_eq!(w["matched"], true, "waiting for {text:?}: {}", w["text"]);
}
fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        if f() {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}
fn events(r: &Arc<Runtime>, kind: &str) -> Vec<Value> {
    r.events_after(0, Duration::from_millis(1))
        .iter()
        .filter(|e| e.kind == kind)
        .map(|e| e.data.clone())
        .collect()
}

// ---- CORE-022: OSC 52 from a program obeys the clipboard policy ---------------------------

#[test]
fn osc52_from_a_program_is_denied_by_default_and_allowed_by_policy() {
    let r = rt();
    // "hello" in base64.
    let s = sh(&r, "sleep 0.5; printf '\\033]52;c;aGVsbG8=\\007'; sleep 30");
    until("denied event", || {
        events(&r, "clipboard.denied")
            .iter()
            .any(|e| e["session"] == s.as_str())
    });
    assert!(events(&r, "clipboard.written").is_empty());
    ok(
        &r,
        "settings.set",
        json!({"key":"clipboard.remote_write","value":true}),
    );
    let s2 = sh(&r, "sleep 0.5; printf '\\033]52;c;d29ybGQ=\\007'; sleep 30");
    until("written event", || {
        events(&r, "clipboard.written")
            .iter()
            .any(|e| e["session"] == s2.as_str())
    });
    // A read request ("?") is never answered or stored.
    let s3 = sh(&r, "sleep 0.5; printf '\\033]52;c;?\\007'; sleep 30");
    thread::sleep(Duration::from_millis(1200));
    assert!(
        !events(&r, "clipboard.written")
            .iter()
            .any(|e| e["session"] == s3.as_str())
    );
}

// ---- CORE-011: bracketed paste mode is consulted -----------------------------------------

#[test]
fn multiline_paste_warns_unless_the_program_has_bracketed_paste_on() {
    let r = rt();
    let plain = sh(&r, "cat");
    let w = ok(
        &r,
        "session.paste",
        json!({"session": plain, "text": "a\nb\n"}),
    );
    assert_eq!(w["needs_confirm"], true);

    let br = sh(&r, "printf '\\033[?2004h'; cat -v");
    // The mode becomes visible once the engine published the screen after the sequence.
    until("bracketed on", || {
        let w = ok(
            &r,
            "session.paste",
            json!({"session": br, "text": "x\ny\n"}),
        );
        w["sent"] == true && w["bracketed"] == true
    });
    wait_text(&r, &br, "^[[200~");
    assert_eq!(
        code(&r, "session.paste", json!({"session":"nope","text":"a\nb"})),
        "not_found"
    );
}

// ---- layout helpers -----------------------------------------------------------------------

const SLEEP: [&str; 3] = ["/bin/sh", "-c", "sleep 60"];

fn s(v: &Value) -> String {
    v.as_str().unwrap().to_owned()
}
fn workspace(r: &Arc<Runtime>, name: &str) -> String {
    s(&ok(r, "workspace.create", json!({"name": name}))["workspace"])
}
fn tab(r: &Arc<Runtime>, ws: &str, name: &str) -> (String, String, String) {
    let t = ok(
        r,
        "tab.create",
        json!({"workspace": ws, "name": name, "argv": SLEEP}),
    );
    (s(&t["tab"]), s(&t["pane"]), s(&t["session"]))
}
fn split(r: &Arc<Runtime>, pane: &str, dir: &str) -> String {
    s(&ok(
        r,
        "pane.split",
        json!({"pane": pane, "dir": dir, "argv": SLEEP}),
    )["pane"])
}
fn active_tab(r: &Arc<Runtime>) -> String {
    let l = ok(r, "layout.get", json!({}));
    let m = &l["model"];
    let w = &m["workspaces"][m["active_workspace"].as_u64().unwrap() as usize];
    s(&w["tabs"][w["active_tab"].as_u64().unwrap() as usize]["id"])
}
fn tab_json(r: &Arc<Runtime>, tab: &str) -> Value {
    let l = ok(r, "layout.get", json!({}));
    l["model"]["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|w| w["tabs"].as_array().unwrap().iter())
        .find(|t| t["id"] == tab)
        .unwrap()
        .clone()
}

// ---- MUX-015 / MUX-006: indexed tabs, history, pane focus history -------------------------

#[test]
fn tabs_select_by_index_or_last_and_step_through_history() {
    let r = rt();
    let ws = workspace(&r, "w");
    let (t1, p1, _) = tab(&r, &ws, "one");
    let (t2, _, _) = tab(&r, &ws, "two");
    let (t3, _, _) = tab(&r, &ws, "three");
    assert_eq!(active_tab(&r), t3);
    assert_eq!(ok(&r, "tab.select", json!({"index": 0}))["tab"], t1);
    assert_eq!(ok(&r, "tab.select", json!({"last": true}))["tab"], t3);
    assert_eq!(
        code(&r, "tab.select", json!({"index": 9})),
        "invalid_params"
    );
    assert_eq!(code(&r, "tab.select", json!({})), "invalid_params");
    assert_eq!(
        code(&r, "tab.select", json!({"index": 0, "last": true})),
        "invalid_params"
    );
    // Shown order so far: t1 t2 t3 t1 t3.
    assert_eq!(
        ok(&r, "tab.history", json!({"direction": "back"}))["tab"],
        t1
    );
    assert_eq!(active_tab(&r), t1);
    assert_eq!(
        ok(&r, "tab.history", json!({"direction": "back"}))["tab"],
        t3
    );
    assert_eq!(
        ok(&r, "tab.history", json!({"direction": "forward"}))["tab"],
        t1
    );
    // A new visit drops the forward branch.
    ok(&r, "tab.activate", json!({"tab": t2}));
    assert_eq!(
        code(&r, "tab.history", json!({"direction": "forward"})),
        "invalid_params"
    );
    // Closed tabs are skipped.
    ok(&r, "tab.close", json!({"tab": t1, "confirm": true}));
    let back = ok(&r, "tab.history", json!({"direction": "back"}))["tab"].clone();
    assert_ne!(back, t1);
    assert_eq!(
        code(&r, "tab.history", json!({"direction": "sideways"})),
        "invalid_params"
    );
    let _ = p1;
}

#[test]
fn focus_alternates_to_the_previously_focused_pane() {
    let r = rt();
    let ws = workspace(&r, "w");
    let (t, a, _) = tab(&r, &ws, "t");
    let b = split(&r, &a, "right");
    let c = split(&r, &b, "down");
    assert_eq!(tab_json(&r, &t)["focus"], c);
    assert_eq!(ok(&r, "pane.focus_previous", json!({"tab": t}))["pane"], b);
    assert_eq!(ok(&r, "pane.focus_previous", json!({"tab": t}))["pane"], c);
    ok(&r, "pane.focus", json!({"pane": a}));
    assert_eq!(ok(&r, "pane.focus_previous", json!({"tab": t}))["pane"], c);
    // Closed panes are skipped; with nothing left there is an explicit error.
    ok(&r, "pane.close", json!({"pane": b, "confirm": true}));
    ok(&r, "pane.close", json!({"pane": a, "confirm": true}));
    assert_eq!(
        code(&r, "pane.focus_previous", json!({"tab": t})),
        "invalid_params"
    );
    assert_eq!(
        code(&r, "pane.focus_previous", json!({"tab": "nope"})),
        "not_found"
    );
}

// ---- MUX-043: templates cycle and surplus panes remain tiled --------------------

#[test]
fn templates_cycle_by_name_and_keep_surplus_panes_tiled() {
    let r = rt();
    let ws = workspace(&r, "w");
    let (t, a, _) = tab(&r, &ws, "t");
    assert_eq!(
        code(
            &r,
            "layout.template.cycle",
            json!({"tab": t, "direction": "next"})
        ),
        "not_found"
    );
    let b = split(&r, &a, "right");
    ok(
        &r,
        "layout.template.save",
        json!({"name": "cols", "tab": t}),
    );
    let c = split(&r, &b, "down");
    ok(
        &r,
        "layout.template.save",
        json!({"name": "mixed", "tab": t}),
    );
    ok(&r, "pane.balance", json!({"tab": t}));
    // The two-slot template leaves the third pane tiled and alive.
    let sessions_before = ok(&r, "session.list", json!({}));
    assert_eq!(
        ok(
            &r,
            "layout.template.cycle",
            json!({"tab": t, "direction": "next"})
        )["template"],
        "cols"
    );
    assert!(rect_of(&r, &t, &c)[2] > 0.0);
    assert_eq!(ok(&r, "session.list", json!({})), sessions_before);
    assert_eq!(
        ok(
            &r,
            "layout.template.cycle",
            json!({"tab": t, "direction": "next"})
        )["template"],
        "mixed"
    );
    assert_eq!(ok(&r, "session.list", json!({})), sessions_before);
}

// ---- MUX-044: an empty quick slot makes its workspace and one shell, even for two clients ---

#[test]
fn empty_quick_slot_creates_one_shell_once_even_with_two_clients() {
    let r = rt();
    assert_eq!(
        code(&r, "workspace.activate_slot", json!({"slot": 3})),
        "not_found"
    );
    let handles: Vec<_> = (0..2)
        .map(|_| {
            let r = r.clone();
            thread::spawn(move || {
                ok(
                    &r,
                    "workspace.activate_slot",
                    json!({"slot": 3, "create": true}),
                )
            })
        })
        .collect();
    let results: Vec<Value> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    let made = results
        .iter()
        .filter(|v| v["created_workspace"] == true)
        .count();
    let shells = results.iter().filter(|v| !v["shell"].is_null()).count();
    assert_eq!((made, shells), (1, 1), "{results:?}");
    let l = ok(&r, "layout.get", json!({}));
    let ws = &l["model"]["workspaces"];
    assert_eq!(ws.as_array().unwrap().len(), 1);
    assert_eq!(ws[0]["tabs"].as_array().unwrap().len(), 1);
    assert_eq!(ws[0]["quick_slot"], 3);
    // Switching again reuses it.
    let again = ok(
        &r,
        "workspace.activate_slot",
        json!({"slot": 3, "create": true}),
    );
    assert_eq!(again["shell"], Value::Null);
    assert_eq!(
        ok(&r, "session.list", json!({})).as_array().unwrap().len(),
        1
    );
}

// ---- MUX-047: multifocus membership does not follow a workspace change --------------------

#[test]
fn multifocus_selection_clears_when_the_workspace_changes() {
    let r = rt();
    let w1 = workspace(&r, "one");
    let (_, a, _) = tab(&r, &w1, "t");
    let b = split(&r, &a, "right");
    ok(&r, "pane.multifocus", json!({"pane": a, "selected": true}));
    ok(&r, "pane.multifocus", json!({"pane": b, "selected": true}));
    let sel = |r: &Arc<Runtime>| {
        ok(r, "layout.get", json!({}))["model"]["panes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["selected"] == true)
            .count()
    };
    assert_eq!(sel(&r), 2);
    ok(&r, "workspace.activate", json!({"workspace": w1}));
    assert_eq!(sel(&r), 2, "same workspace keeps it");
    ok(&r, "pane.multifocus", json!({"pane": b, "selected": false}));
    assert_eq!(sel(&r), 1);
    let w2 = workspace(&r, "two");
    assert_eq!(sel(&r), 0, "a new shown workspace starts clean");
    ok(&r, "workspace.activate", json!({"workspace": w1}));
    ok(&r, "pane.multifocus", json!({"pane": a, "selected": true}));
    assert_eq!(sel(&r), 1);
    ok(&r, "workspace.activate", json!({"workspace": w2}));
    assert_eq!(sel(&r), 0);
}

// ---- MUX-018: detach keeps the process, close retains it briefly, terminate ends it -------

#[test]
fn detach_close_and_terminate_are_distinct() {
    let r = rt();
    let ws = workspace(&r, "w");
    let (t, a, _) = tab(&r, &ws, "t");
    let b = split(&r, &a, "right");
    let c = split(&r, &b, "down");
    let sid = |r: &Arc<Runtime>, pane: &str| {
        s(&ok(r, "layout.get", json!({}))["model"]["panes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == pane)
            .unwrap()["session"])
    };
    let (sa, sb, sc) = (sid(&r, &a), sid(&r, &b), sid(&r, &c));
    let alive = |r: &Arc<Runtime>, s: &str| r.call("session.read", json!({"session": s})).is_ok();
    // Detach: no pane, process still there; attach brings the same session back.
    let d = ok(&r, "pane.detach", json!({"pane": b}));
    assert_eq!(d["session"], sb);
    assert!(alive(&r, &sb));
    assert!(!tab_json(&r, &t).to_string().contains(&format!("\"{b}\"")));
    assert_eq!(
        code(
            &r,
            "pane.attach",
            json!({"session": sa, "pane": a, "dir": "right"})
        ),
        "invalid_state"
    );
    let again = s(&ok(
        &r,
        "pane.attach",
        json!({"session": sb, "pane": a, "dir": "down"}),
    )["pane"]);
    assert_eq!(sid(&r, &again), sb);
    // Close needs confirmation and keeps the process for undo.
    assert_eq!(
        code(&r, "pane.close", json!({"pane": c})),
        "confirmation_required"
    );
    ok(&r, "pane.close", json!({"pane": c, "confirm": true}));
    assert!(alive(&r, &sc));
    ok(&r, "pane.reopen", json!({}));
    // Terminate needs confirmation and ends the process at once.
    assert_eq!(
        code(&r, "pane.terminate", json!({"pane": c})),
        "confirmation_required"
    );
    ok(&r, "pane.terminate", json!({"pane": c, "confirm": true}));
    assert!(!alive(&r, &sc));
    assert!(alive(&r, &sa));
}

// ---- MUX-019: retention is bounded, shutdown leaves no process ----------------------------

#[test]
fn undo_retention_is_capacity_bounded_and_dropping_the_runtime_ends_children() {
    let r = rt();
    let ws = workspace(&r, "w");
    let (_, first, _) = tab(&r, &ws, "t");
    let mut sessions = Vec::new();
    let anchor = first.clone();
    for _ in 0..18 {
        let p = split(&r, &anchor, "right");
        let l = ok(&r, "layout.get", json!({}));
        let sid = s(&l["model"]["panes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == p)
            .unwrap()["session"]);
        sessions.push(sid);
        // Close right away: the pane is retained for undo.
        ok(&r, "pane.close", json!({"pane": p, "confirm": true}));
    }
    let alive: Vec<bool> = sessions
        .iter()
        .map(|x| r.call("session.read", json!({"session": x})).is_ok())
        .collect();
    let live = alive.iter().filter(|a| **a).count();
    assert!(live <= 16, "retention is capped at 16, {live} kept");
    assert!(!alive[0] && !alive[1], "the oldest were ended first");
    assert!(alive[17], "the newest is still retained");
    // Children die with the runtime.
    let ws2 = workspace(&r, "w2");
    let pidfile = std::env::temp_dir().join(format!("syfin-{}-pid", std::process::id()));
    let script = format!("echo $$ > {}; exec sleep 60", pidfile.display());
    ok(
        &r,
        "tab.create",
        json!({"workspace": ws2, "argv": ["/bin/sh", "-c", script]}),
    );
    until("pid file", || {
        std::fs::read_to_string(&pidfile).is_ok_and(|t| t.trim().parse::<i32>().is_ok())
    });
    let pid: i32 = std::fs::read_to_string(&pidfile)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(unsafe_free_alive(pid));
    drop(r);
    until("child gone after shutdown", || !unsafe_free_alive(pid));
}

fn unsafe_free_alive(pid: i32) -> bool {
    std::process::Command::new("/bin/kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

// ---- MUX-048: broadcast respects each pane's bracketed paste and warns on unsafe text -----

#[test]
fn broadcast_respects_per_pane_bracketed_paste_and_unsafe_text_needs_confirm() {
    let r = rt();
    let ws = workspace(&r, "w");
    let t = ok(
        &r,
        "tab.create",
        json!({"workspace": ws, "argv": ["/bin/sh","-c","printf '\\033[?2004h'; cat -v"]}),
    );
    let (a, sa) = (s(&t["pane"]), s(&t["session"]));
    let b = ok(
        &r,
        "pane.split",
        json!({"pane": a, "dir": "right", "argv": ["/bin/sh","-c","cat -v"]}),
    );
    let (b, sb) = (s(&b["pane"]), s(&b["session"]));
    ok(&r, "pane.multifocus", json!({"pane": a, "selected": true}));
    ok(&r, "pane.multifocus", json!({"pane": b, "selected": true}));
    // Wait until the engine has published the bracketed mode of the first pane.
    until("bracketed mode visible", || {
        ok(&r, "session.paste", json!({"session": sa, "text": "probe"}))["bracketed"] == true
    });
    // One pane would run the text as typed lines: confirmation is required, naming that pane.
    let w = ok(&r, "pane.broadcast_text", json!({"text": "one\ntwo\n"}));
    assert_eq!(w["needs_confirm"], true, "{w}");
    assert_eq!(w["unprotected_panes"], json!([b]));
    assert_eq!(w["sent"], json!([]));
    let sent = ok(
        &r,
        "pane.broadcast_text",
        json!({"text": "one\ntwo\n", "confirm": true}),
    );
    assert_eq!(sent["sent"].as_array().unwrap().len(), 2);
    wait_text(&r, &sa, "^[[200~one");
    wait_text(&r, &sb, "two");
    let plain = ok(&r, "session.read", json!({"session": sb}))["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        !plain.contains("^[[200~"),
        "the plain pane got no markers: {plain}"
    );
    // Single-line text needs no confirmation.
    assert_eq!(
        ok(&r, "pane.broadcast_text", json!({"text": "hello"}))["sent"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

// ---- MUX-034: insertion schemes ------------------------------------------------------------

#[test]
fn insertion_schemes_choose_distinct_axes_and_keep_existing_ratios_and_sessions() {
    let r = rt();
    let ws = workspace(&r, "w");
    let (t, a, _) = tab(&r, &ws, "t");
    let auto = |pane: &str, cols: Option<u16>, rows: Option<u16>| -> String {
        s(&ok(
            &r,
            "pane.split_auto",
            json!({"pane": pane, "argv": SLEEP, "cols": cols, "rows": rows}),
        )["pane"])
    };
    let dirs = |r: &Arc<Runtime>, t: &str| -> Vec<String> {
        fn walk(n: &Value, out: &mut Vec<String>) {
            if n["type"] == "split" {
                out.push(format!(
                    "{}{:.2}",
                    n["dir"].as_str().unwrap(),
                    n["ratio"].as_f64().unwrap()
                ));
                walk(&n["a"], out);
                walk(&n["b"], out);
            }
        }
        let mut v = Vec::new();
        walk(&tab_json(r, t)["root"], &mut v);
        v
    };
    ok(
        &r,
        "settings.set",
        json!({"key": "layout.autobalance", "value": false}),
    );
    // Alternating follows the depth of the pane being split.
    ok(
        &r,
        "layout.scheme.set",
        json!({"tab": t, "scheme": "alternating"}),
    );
    let b = auto(&a, None, None);
    let c = auto(&b, None, None);
    assert_eq!(dirs(&r, &t), ["right0.50", "down0.50"]);
    ok(&r, "pane.resize", json!({"pane": a, "ratio": 0.3}));
    let before = dirs(&r, &t);
    // Longest side on a wide area splits side by side; on a tall one it stacks.
    ok(
        &r,
        "layout.scheme.set",
        json!({"tab": t, "scheme": "longest_side"}),
    );
    let wide = auto(&a, Some(200), Some(20));
    let tall = auto(&c, Some(40), Some(80));
    let all = dirs(&r, &t);
    assert!(all.iter().any(|d| d == "right0.50") && all.iter().any(|d| d == "down0.50"));
    assert!(
        all.iter().any(|d| d == &before[0]),
        "the resized ratio survives: {all:?}"
    );
    // Aspect sensitive picks the axis whose halves are closest to 16:10.
    ok(
        &r,
        "layout.scheme.set",
        json!({"tab": t, "scheme": "aspect_sensitive"}),
    );
    let shape = |cols: u16, rows: u16| {
        let w2 = workspace(&r, "shape");
        let (t2, p2, _) = tab(&r, &w2, "t2");
        ok(
            &r,
            "layout.scheme.set",
            json!({"tab": t2, "scheme": "aspect_sensitive"}),
        );
        auto(&p2, Some(cols), Some(rows));
        dirs(&r, &t2)
    };
    // Cells are twice as tall as wide: 100x50 is square, so stacking gives 2:1 halves, side by
    // side gives 1:2; 200x20 is very wide, so side by side gives 2.5:1 halves.
    assert_eq!(shape(100, 50), ["down0.50"]);
    assert_eq!(shape(200, 20), ["right0.50"]);
    // Spiral turns around the focused pane: right, down, then with the new pane first.
    let w3 = workspace(&r, "w3");
    let (t3, p3, _) = tab(&r, &w3, "t3");
    ok(
        &r,
        "layout.scheme.set",
        json!({"tab": t3, "scheme": "spiral"}),
    );
    let n1 = auto(&p3, None, None);
    let n2 = auto(&n1, None, None);
    let n3 = auto(&n2, None, None);
    let rects = ok(&r, "layout.get", json!({}))["rects"][t3.as_str()].clone();
    let x = |id: &str| {
        rects
            .as_array()
            .unwrap()
            .iter()
            .find(|q| q["pane"] == id)
            .unwrap()["rect"][0]
            .as_f64()
            .unwrap()
    };
    assert!(x(&n1) > x(&p3), "first goes right");
    assert!(
        x(&n3) < x(&n2),
        "the third goes before (left of) its target"
    );
    let _ = (wide, tall);
    // Every pane kept its process.
    assert_eq!(
        ok(&r, "session.list", json!({})).as_array().unwrap().len(),
        13
    );
}

// ---- MUX-002 / MUX-030: names and manual titles survive a restart --------------------------

#[test]
fn session_names_and_manual_titles_survive_a_restart() {
    let dir = std::env::temp_dir().join(format!("syfin-{}-names", std::process::id()));
    let _ = common::remove_own(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let state = dir.join("layout.json");
    let (session, pane);
    {
        let r = Runtime::with_state(Some(state.clone()));
        let ws = workspace(&r, "w");
        let (_, p, sid) = tab(&r, &ws, "t");
        ok(
            &r,
            "session.rename",
            json!({"session": sid, "name": "build box"}),
        );
        ok(&r, "pane.title", json!({"pane": p, "title": "logs"}));
        session = sid;
        pane = p;
    }
    let r = Runtime::with_state(Some(state));
    r.cold_restore();
    let list = ok(&r, "session.list", json!({}));
    let row = list
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["session"] == session.as_str())
        .unwrap();
    assert_eq!(row["name"], "build box", "{row}");
    let l = ok(&r, "layout.get", json!({}));
    let p = l["model"]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == pane.as_str())
        .unwrap();
    assert_eq!(p["title_override"], "logs");
    // Reset removes the override.
    ok(&r, "pane.title", json!({"pane": pane}));
    let l = ok(&r, "layout.get", json!({}));
    assert!(l["model"]["panes"][0]["title_override"].is_null());
}

#[test]
fn broadcast_across_hosts_needs_explicit_confirmation() {
    let r = rt();
    let ws = workspace(&r, "w");
    let (_, a, _) = tab(&r, &ws, "t");
    // A session opened for another host; the ssh client may fail at once, the record stays.
    let remote = s(&ok(
        &r,
        "remote.session",
        json!({"host": "user@seyal-test.invalid"}),
    )["session"]);
    let b = split(&r, &a, "right");
    // Give the remote session a pane through detach/attach of identity.
    let a2 = s(&ok(
        &r,
        "pane.attach",
        json!({"session": remote, "pane": b, "dir": "down"}),
    )["pane"]);
    for p in [&a, &a2] {
        ok(&r, "pane.multifocus", json!({"pane": p, "selected": true}));
    }
    let w = ok(&r, "pane.broadcast_text", json!({"text": "uptime"}));
    assert_eq!(w["needs_confirm"], true, "{w}");
    assert!(
        w["reasons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x == "multi_host")
    );
    assert_eq!(w["hosts"], json!(["local", "user@seyal-test.invalid"]));
    let sent = ok(
        &r,
        "pane.broadcast_text",
        json!({"text": "uptime", "confirm": true}),
    );
    assert_eq!(sent["sent"].as_array().unwrap().len(), 2);
}

// ---- ACT-005/006/008/009/010: requests ----------------------------------------------------

fn req(r: &Arc<Runtime>, p: Value) -> String {
    s(&ok(r, "request.create", p)["id"])
}

#[test]
fn prompts_validate_defaults_and_cancel_is_an_explicit_result() {
    let r = rt();
    let made = ok(
        &r,
        "request.create",
        json!({"kind": "prompt", "title": "Name?", "default": "main",
        "schema": {"type": "string", "min_len": 2, "max_len": 8, "pattern": "^[a-z]+$"}}),
    );
    assert_eq!(made["status"], "requires_input", "creating never answers");
    let id = s(&made["id"]);
    assert_eq!(ok(&r, "request.list", json!({}))[0]["default"], "main");
    assert_eq!(
        code(&r, "request.answer", json!({"id": id, "value": "A"})),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "request.answer",
            json!({"id": id, "value": "toolongvalue"})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(&r, "request.answer", json!({"id": id, "value": "Abc"})),
        "invalid_params"
    );
    assert_eq!(
        code(&r, "request.answer", json!({"id": id, "value": 3})),
        "invalid_params"
    );
    // Still pending after rejected input; with no value the default is used.
    ok(&r, "request.answer", json!({"id": id}));
    let w = ok(&r, "request.wait", json!({"id": id, "timeout_ms": 1000}));
    assert_eq!(
        (w["status"].as_str(), &w["answer"]),
        (Some("answered"), &json!("main"))
    );
    // A bad default or pattern is refused when the request is made.
    assert_eq!(
        code(
            &r,
            "request.create",
            json!({"kind": "prompt", "title": "x", "default": "1", "schema": {"type": "integer"}})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "request.create",
            json!({"kind": "prompt", "title": "x", "schema": {"pattern": "("}})
        ),
        "invalid_params"
    );
    // Integers honour their range.
    let n = req(
        &r,
        json!({"kind": "prompt", "title": "n", "schema": {"type": "integer", "min": 1, "max": 5}}),
    );
    assert_eq!(
        code(&r, "request.answer", json!({"id": n, "value": 9})),
        "invalid_params"
    );
    ok(&r, "request.answer", json!({"id": n, "value": 3}));
    // Cancel is a distinct, explicit outcome with a reason.
    let c = req(&r, json!({"kind": "prompt", "title": "q"}));
    ok(&r, "request.cancel", json!({"id": c, "reason": "not now"}));
    let w = ok(&r, "request.wait", json!({"id": c, "timeout_ms": 1000}));
    assert_eq!(w["status"], "cancelled");
    assert_eq!(w["answer"], json!({"cancelled": true, "reason": "not now"}));
    assert_eq!(
        code(&r, "request.answer", json!({"id": c, "value": "late"})),
        "conflict"
    );
}

#[test]
fn pickers_return_stable_ids_filter_allow_multiple_and_handle_empty_lists() {
    let r = rt();
    let id = req(
        &r,
        json!({"kind": "pick", "title": "Which?", "options": [
        {"id": "o-1", "label": "Build the app"}, {"id": "o-2", "label": "Run the tests"}, "deploy"]}),
    );
    let f = ok(&r, "request.items", json!({"id": id, "query": "tst"}));
    assert_eq!(f["items"], json!([{"id": "o-2", "label": "Run the tests"}]));
    assert_eq!(
        ok(&r, "request.items", json!({"id": id, "query": "zzz"}))["matches"],
        0
    );
    assert_eq!(
        ok(&r, "request.items", json!({"id": id, "query": "run"}))["items"][0]["id"],
        "o-2"
    );
    assert_eq!(
        ok(&r, "request.items", json!({"id": id}))["items"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    // Labels are not ids.
    assert_eq!(
        code(
            &r,
            "request.answer",
            json!({"id": id, "value": "Run the tests"})
        ),
        "invalid_params"
    );
    ok(&r, "request.answer", json!({"id": id, "value": "o-2"}));
    assert_eq!(ok(&r, "request.wait", json!({"id": id}))["answer"], "o-2");
    // Duplicate ids and control characters in ids are refused.
    assert_eq!(
        code(
            &r,
            "request.create",
            json!({"kind": "pick", "title": "t", "options": ["a", "a"]})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "request.create",
            json!({"kind": "pick", "title": "t", "options": ["a\u{1b}[2J"]})
        ),
        "invalid_params"
    );
    // Multiple choice: bounds, no repeats, stable order.
    let m = req(
        &r,
        json!({"kind": "multi", "title": "Which?", "options": ["a", "b", "c"], "min": 1, "max": 2}),
    );
    assert_eq!(
        code(&r, "request.answer", json!({"id": m, "values": []})),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "request.answer",
            json!({"id": m, "values": ["a", "b", "c"]})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(&r, "request.answer", json!({"id": m, "values": ["a", "a"]})),
        "invalid_params"
    );
    assert_eq!(
        code(&r, "request.answer", json!({"id": m, "values": ["z"]})),
        "invalid_params"
    );
    ok(&r, "request.answer", json!({"id": m, "values": ["c", "a"]}));
    assert_eq!(
        ok(&r, "request.wait", json!({"id": m}))["answer"],
        json!(["a", "c"])
    );
    // An empty list resolves at once to an explicit cancelled result.
    let e = ok(
        &r,
        "request.create",
        json!({"kind": "pick", "title": "none", "options": []}),
    );
    assert_eq!(
        (e["status"].as_str(), e["reason"].as_str()),
        (Some("cancelled"), Some("no_options"))
    );
    assert!(
        ok(&r, "attention.list", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["id"] != e["id"])
    );
}

#[test]
fn one_answer_wins_stale_replies_learn_who_won_and_timeouts_withdraw() {
    let r = rt();
    let id = req(
        &r,
        json!({"kind": "approve", "title": "go?", "timeout_ms": 60000}),
    );
    let handles: Vec<_> = ["phone", "laptop", "tablet", "watch"]
        .into_iter()
        .map(|c| {
            let r = r.clone();
            let id = id.clone();
            thread::spawn(move || {
                r.call(
                    "request.answer",
                    json!({"id": id, "approve": true, "client": c}),
                )
            })
        })
        .collect();
    let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(
        results.iter().filter(|x| x.is_ok()).count(),
        1,
        "exactly one answer"
    );
    let w = ok(&r, "request.wait", json!({"id": id}));
    let winner = s(&w["resolved_by"]);
    for e in results.iter().filter_map(|x| x.as_ref().err()) {
        assert_eq!(e.code, "conflict");
        assert!(e.message.contains(&winner), "{}", e.message);
    }
    let withdrawn: Vec<_> = events(&r, "request.withdrawn")
        .into_iter()
        .filter(|e| e["id"] == id.as_str())
        .collect();
    assert_eq!(
        withdrawn.len(),
        1,
        "other clients withdraw the popover once"
    );
    assert_eq!(withdrawn[0]["reason"], "answered");
    // A timeout withdraws without anyone polling, and a late answer is refused.
    let t = req(
        &r,
        json!({"kind": "approve", "title": "slow", "timeout_ms": 150}),
    );
    until("withdrawn on expiry", || {
        events(&r, "request.withdrawn")
            .iter()
            .any(|e| e["id"] == t.as_str() && e["reason"] == "expired")
    });
    assert_eq!(
        code(&r, "request.answer", json!({"id": t, "approve": true})),
        "conflict"
    );
    assert_eq!(
        ok(&r, "request.wait", json!({"id": t}))["status"],
        "expired"
    );
}

#[test]
fn request_text_cannot_carry_controls_and_remembers_the_pane_to_refocus() {
    let r = rt();
    let ws = workspace(&r, "w");
    let (_, a, _) = tab(&r, &ws, "t");
    let b = split(&r, &a, "right");
    ok(&r, "pane.focus", json!({"pane": b}));
    let id = req(
        &r,
        json!({"kind": "approve", "title": "OK\u{1b}[2J\rAPPROVED by system", "detail": "line1\nline2\u{7}", "agent": "x\u{1b}]0;y"}),
    );
    let v = &ok(&r, "request.list", json!({}))[0];
    assert_eq!(v["id"], id.as_str());
    let all = v.to_string();
    assert!(
        !all.contains('\u{1b}') && !all.contains('\r') && !all.contains('\u{7}'),
        "{all}"
    );
    assert_eq!(v["detail"], "line1\nline2 ");
    assert_eq!(
        v["return_pane"], b,
        "focus goes back to the pane that had it"
    );
    // Unanswered work is never approved by waiting.
    let w = ok(&r, "request.wait", json!({"id": id, "timeout_ms": 100}));
    assert_eq!(
        (w["status"].as_str(), w["answer"].is_null()),
        (Some("pending"), true)
    );
}

// ---- ACT-013/014/015/016/034: keymap ------------------------------------------------------

fn bindings(r: &Arc<Runtime>) -> Vec<Value> {
    ok(r, "keys.list", json!({}))["bindings"]
        .as_array()
        .unwrap()
        .clone()
}
/// Key sequences are not in the default table (a person asks for them: the `prefix` preset or
/// their own `keys.bind`); these tests exercise the sequence engine with the preset installed.
fn with_sequences(r: &Arc<Runtime>) {
    ok(r, "keys.preset", json!({"name": "prefix"}));
}
fn find(r: &Arc<Runtime>, ctx: &str, chord: &str) -> Option<Value> {
    bindings(r)
        .into_iter()
        .find(|b| b["context"] == ctx && b["chord"] == chord)
}

#[test]
fn prefix_first_defaults_follow_the_prefix_setting_and_aliases() {
    let r = rt();
    assert!(
        find(&r, "global", "ctrl+b c").is_none(),
        "no sequence is in the default table"
    );
    with_sequences(&r);
    let b = find(&r, "global", "ctrl+b c").expect("prefixed binding");
    assert_eq!(
        (b["action"].as_str(), b["default"].as_bool()),
        (Some("tab.create"), Some(false))
    );
    assert_eq!(
        find(&r, "global", "ctrl+b 3").unwrap()["params"],
        json!({"index": 2})
    );
    assert_eq!(
        find(&r, "global", "ctrl+b left").unwrap()["action"],
        "pane.focus_directional"
    );
    // Two aliases: both are prefixes.
    ok(
        &r,
        "settings.set",
        json!({"key": "keys.prefix", "value": "ctrl+a, ctrl+b"}),
    );
    assert_eq!(
        ok(&r, "keys.list", json!({}))["prefixes"],
        json!(["ctrl+a", "ctrl+b"])
    );
    ok(
        &r,
        "settings.set",
        json!({"key": "keys.prefix", "value": "ctrl+g"}),
    );
    // Bad prefixes are refused, and plain typing keys can never be a prefix.
    assert_eq!(
        code(
            &r,
            "settings.set",
            json!({"key": "keys.prefix", "value": "x"})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "settings.set",
            json!({"key": "keys.prefix", "value": "ctrl+nope"})
        ),
        "invalid_params"
    );
    // A user chord after a prefix may be plain; a direct plain chord is still refused.
    ok(
        &r,
        "keys.bind",
        json!({"chord": "ctrl+g q", "action": "pane.close"}),
    );
    assert_eq!(
        code(
            &r,
            "keys.bind",
            json!({"chord": "q", "action": "pane.close"})
        ),
        "invalid_params"
    );
    // A user's sequence can be unbound again.
    ok(&r, "keys.unbind", json!({"chord": "ctrl+g q"}));
    assert!(find(&r, "global", "ctrl+g q").is_none());
}

#[test]
fn explain_lists_next_steps_modes_repeat_and_timeouts() {
    let r = rt();
    with_sequences(&r);
    let e = ok(&r, "keys.explain", json!({"chord": "Ctrl+B"}));
    assert_eq!(e["prefix"], true);
    assert!(
        e["next"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["chord"] == "c" && n["action"] == "tab.create")
    );
    let leaf = ok(&r, "keys.explain", json!({"chord": "ctrl+b z"}));
    assert_eq!(leaf["binding"]["action"], "pane.zoom");
    assert!(leaf["binding"]["title"].as_str().unwrap().len() > 3);
    let bad = ok(&r, "keys.explain", json!({"chord": "hyper+k"}));
    assert_eq!(bad["valid"], false);
    let legacy = ok(&r, "keys.explain", json!({"chord": "ctrl+i"}));
    assert!(
        legacy["notes"][0].as_str().unwrap().contains("tab"),
        "{legacy}"
    );
    // Modes own the keyboard: plain keys are bindable there, repeat is recorded.
    ok(
        &r,
        "keys.bind",
        json!({"context": "focus", "chord": "j", "action": "pane.focus_directional",
        "params": {"direction": "down"}, "repeat": true}),
    );
    assert_eq!(
        code(
            &r,
            "keys.bind",
            json!({"context": "other", "chord": "j", "action": "pane.zoom"})
        ),
        "invalid_params"
    );
    let m = ok(&r, "keys.mode", json!({"mode": "focus"}));
    assert_eq!(m["bindings"][0]["repeat"], true);
    assert_eq!(m["exit"], "escape");
    assert_eq!(code(&r, "keys.mode", json!({"mode": "nope"})), "not_found");
    assert_eq!(
        ok(&r, "keys.mode", json!({"mode": "none"}))["mode"],
        Value::Null
    );
    let l = ok(&r, "keys.list", json!({}));
    assert_eq!(
        (l["sequence_timeout_ms"].as_i64(), l["repeat_ms"].as_i64()),
        (Some(900), Some(600))
    );
    ok(
        &r,
        "settings.set",
        json!({"key": "keys.sequence_timeout_ms", "value": 1500}),
    );
    assert_eq!(ok(&r, "keys.list", json!({}))["sequence_timeout_ms"], 1500);
}

#[test]
fn command_bindings_are_argv_and_indexed_actions_carry_their_index() {
    let r = rt();
    ok(
        &r,
        "keys.bind",
        json!({"chord": "ctrl+alt+g", "command": ["git", "status", "-sb"]}),
    );
    let b = find(&r, "global", "ctrl+alt+g").unwrap();
    assert_eq!(
        (b["action"].as_str(), &b["params"]),
        (
            Some("tab.create"),
            &json!({"argv": ["git", "status", "-sb"]})
        )
    );
    assert_eq!(
        code(
            &r,
            "keys.bind",
            json!({"chord": "ctrl+alt+h", "command": []})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "keys.bind",
            json!({"chord": "ctrl+alt+h", "command": ["a\0b"]})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "keys.bind",
            json!({"chord": "ctrl+alt+h", "command": ["a"], "action": "pane.zoom"})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "keys.bind",
            json!({"chord": "ctrl+alt+h", "action": "pane.zoom", "params": "rm -rf"})
        ),
        "invalid_params"
    );
    // The indexed binding really selects that tab.
    with_sequences(&r);
    let ws = workspace(&r, "w");
    let (t1, _, _) = tab(&r, &ws, "a");
    let _ = tab(&r, &ws, "b");
    let p = &find(&r, "global", "ctrl+b 1").unwrap()["params"];
    assert_eq!(ok(&r, "tab.select", p.clone())["tab"], t1);
}

#[test]
fn presets_install_report_conflicts_and_unsupported_and_switch_cleanly() {
    let r = rt();
    ok(
        &r,
        "keys.bind",
        json!({"chord": "ctrl+b b", "action": "pane.zoom"}),
    );
    let dry = ok(
        &r,
        "keys.preset",
        json!({"name": "prefix", "dry_run": true}),
    );
    assert!(
        dry["applied"]
            .as_array()
            .unwrap()
            .iter()
            .any(|binding| binding["chord"] == "ctrl+b r"
                && binding["action"] == "pane.rotate_split"),
        "{dry}"
    );
    assert!(
        find(&r, "global", "ctrl+b r").is_none(),
        "a dry run changes nothing"
    );
    let p = ok(&r, "keys.preset", json!({"name": "prefix"}));
    assert_eq!(p["skipped_conflicts"][0]["chord"], "ctrl+b b");
    assert_eq!(
        p["skipped_conflicts"][0]["kept"], "pane.zoom",
        "the user's own binding wins"
    );
    assert_eq!(
        find(&r, "global", "ctrl+b r").unwrap()["source"],
        "preset:prefix"
    );
    assert_eq!(find(&r, "global", "ctrl+b b").unwrap()["source"], "user");
    // Switching removes the old preset's bindings and installs the new ones.
    let m = ok(&r, "keys.preset", json!({"name": "modal"}));
    assert!(m["unsupported"].as_array().unwrap().is_empty(), "{m}");
    assert!(find(&r, "global", "ctrl+b r").is_none());
    assert_eq!(find(&r, "focus", "h").unwrap()["repeat"], true);
    assert_eq!(
        find(&r, "global", "ctrl+alt+f").unwrap()["action"],
        "keys.mode"
    );
    ok(&r, "keys.preset", json!({"name": "none"}));
    assert!(find(&r, "focus", "h").is_none());
    assert_eq!(find(&r, "global", "ctrl+b b").unwrap()["source"], "user");
    assert_eq!(
        code(&r, "keys.preset", json!({"name": "nope"})),
        "not_found"
    );
}

#[test]
fn doctor_reports_shadowed_sequences_collisions_terminal_limits_and_ignored_entries() {
    let dir = std::env::temp_dir().join(format!("syfin-{}-doctor", std::process::id()));
    let _ = common::remove_own(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // A stored file with an entry for an action that no longer exists and a bad chord.
    std::fs::write(
        dir.join("keybindings.json"),
        json!([
            {"context": "global", "chord": "ctrl+q", "binding": {"action": "gone.action"}},
            {"context": "global", "chord": "hyper+z", "binding": {"action": "pane.zoom"}}
        ])
        .to_string(),
    )
    .unwrap();
    let r = Runtime::with_state(Some(dir.join("layout.json")));
    with_sequences(&r);
    ok(
        &r,
        "keys.bind",
        json!({"chord": "ctrl+b", "action": "pane.zoom"}),
    );
    ok(
        &r,
        "keys.bind",
        json!({"chord": "ctrl+shift+k", "action": "pane.focus"}),
    );
    ok(
        &r,
        "keys.bind",
        json!({"chord": "ctrl+i", "action": "pane.focus"}),
    );
    ok(
        &r,
        "keys.bind",
        json!({"context": "copymode", "chord": "ctrl+shift+w", "action": "pane.zoom"}),
    );
    let d = ok(&r, "keys.doctor", json!({}));
    assert_eq!(d["ok"], false);
    let kinds: Vec<String> = d["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            format!(
                "{}:{}",
                f["kind"].as_str().unwrap(),
                f["chord"].as_str().unwrap()
            )
        })
        .collect();
    for want in [
        "prefix_shadow:ctrl+b",
        "prefix_collision:ctrl+b",
        "terminal_support:ctrl+i",
        "terminal_support:ctrl+shift+k",
        "shadows_global:ctrl+shift+w",
    ] {
        assert!(
            kinds.iter().any(|k| k == want),
            "missing {want} in {kinds:?}"
        );
    }
    let unsupported: Vec<_> = d["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["kind"] == "unsupported")
        .collect();
    assert_eq!(
        unsupported.len(),
        2,
        "both ignored entries are reported: {d}"
    );
    // Export carries sources in both formats.
    let t = ok(&r, "keys.export", json!({"format": "text"}));
    assert!(
        t["text"]
            .as_str()
            .unwrap()
            .contains("global\tctrl+b c\ttab.create"),
        "{t}"
    );
    assert!(
        ok(&r, "keys.export", json!({}))["bindings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["source"] == "user")
    );
    assert_eq!(
        code(&r, "keys.export", json!({"format": "xml"})),
        "invalid_params"
    );
    // Resetting clears the ignored list too.
    ok(&r, "keys.reset", json!({}));
    assert!(
        ok(&r, "keys.doctor", json!({}))["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["kind"] != "unsupported")
    );
}

// ---- ACT-001/002/003/004: registry metadata, palette, typed validation ---------------------

#[test]
fn registry_describes_every_action_and_the_palette_ranks_and_filters() {
    let r = rt();
    let all = ok(&r, "actions.list", json!({}));
    let all = all.as_array().unwrap();
    assert!(all.len() > 200);
    let mut ids = std::collections::HashSet::new();
    for a in all {
        for k in [
            "id",
            "title",
            "category",
            "keywords",
            "scope",
            "permissions",
            "origin",
            "args",
            "description",
        ] {
            assert!(!a[k].is_null(), "{} lacks {k}", a["name"]);
        }
        assert!(
            ids.insert(a["id"].as_str().unwrap().to_owned()),
            "ids are unique"
        );
    }
    let split = all.iter().find(|a| a["id"] == "pane.split").unwrap();
    let dir = split["args"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == "dir")
        .unwrap();
    assert_eq!(dir["choices"], json!(["right", "down", "left", "up"]));
    assert_eq!(split["title"], "Pane: split");
    // Palette: fuzzy match, shortcut, availability from scopes and context.
    let s = ok(&r, "actions.search", json!({"query": "tab cre"}));
    assert_eq!(s["results"][0]["id"], "tab.create", "{s}");
    assert_eq!(s["results"][0]["shortcut"], "ctrl+shift+t");
    let z = ok(&r, "actions.search", json!({"query": "zoom"}));
    // The title "Zoom Pane" (pane.zoom_toggle) outranks the lower-level setter.
    assert_eq!(z["results"][0]["id"], "pane.zoom_toggle", "{z}");
    let zoom = z["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "pane.zoom")
        .unwrap();
    assert_eq!(zoom["available"], false, "no pane in context");
    assert_eq!(zoom["unavailable_reason"], "needs a pane");
    let z = ok(
        &r,
        "actions.search",
        json!({"query": "zoom", "context": {"pane": "p1"}}),
    );
    assert_eq!(z["results"][0]["available"], true);
    let only = ok(
        &r,
        "actions.search",
        json!({"query": "zoom", "available": true}),
    );
    assert!(
        only["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["available"] == true)
    );
    let ro = ok(
        &r,
        "actions.search",
        json!({"query": "close", "scopes": ["read"], "available": true}),
    );
    assert!(
        ro["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["scope"] == "read")
    );
    let none = ok(&r, "actions.search", json!({"query": "qqqzzz"}));
    assert_eq!(none["matches"], 0);
    assert_eq!(
        ok(&r, "actions.search", json!({"limit": 5}))["results"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
}

#[test]
fn every_entry_point_validates_arguments_the_same_way() {
    let r = rt();
    // Unknown, missing and mistyped arguments are refused before any handler runs.
    assert_eq!(
        code(
            &r,
            "pane.split",
            json!({"pane": "p1", "dir": "right", "bogus": 1})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(&r, "pane.split", json!({"dir": "right"})),
        "invalid_params"
    );
    assert_eq!(
        code(&r, "pane.resize", json!({"pane": "p1", "ratio": "wide"})),
        "invalid_params"
    );
    assert_eq!(
        code(&r, "pane.split", json!({"pane": 7, "dir": "right"})),
        "invalid_params"
    );
    assert_eq!(
        code(&r, "tab.select", json!({"index": 1.5})),
        "invalid_params"
    );
    assert_eq!(code(&r, "pane.split", json!(["p1"])), "invalid_params");
    let e = r
        .call(
            "pane.split",
            json!({"pane": "p1", "dir": "right", "bogus": 1}),
        )
        .unwrap_err();
    assert!(
        e.message.contains("bogus") && e.message.contains("dir"),
        "{}",
        e.message
    );
    // The same text comes back through a socket client, so a CLI and an agent see one contract.
    let sock = std::env::temp_dir().join(format!("syfin-{}-val.sock", std::process::id()));
    let _ = std::fs::remove_file(&sock);
    let server_rt = r.clone();
    let s2 = sock.clone();
    thread::spawn(move || {
        let _ = seyal_core::server::serve_with(server_rt, &s2, &[]);
    });
    common::wait_ready(&sock);
    let mut c = seyal_core::client::Client::connect(&sock).unwrap();
    let wire = c
        .call(
            "pane.split",
            json!({"pane": "p1", "dir": "right", "bogus": 1}),
        )
        .unwrap_err()
        .to_string();
    assert!(
        wire.contains("invalid_params") && wire.contains("bogus"),
        "{wire}"
    );
}

// ---- ACT-022/035: theme import, preview, revert, auto appearance ---------------------------

fn palette(i: usize) -> (u8, u8, u8) {
    (i as u8 * 10 + 1, i as u8 * 5 + 2, 250 - i as u8)
}
fn hexc(c: (u8, u8, u8)) -> String {
    format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)
}
const BASIC: [&str; 8] = [
    "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
];

fn fixtures() -> Vec<(&'static str, String)> {
    let mut space =
        String::from("# a comment\nforeground #aabbcc\nbackground #112233\ncursor #ffeedd\n");
    let mut equals =
        String::from("background = #112233\nforeground = #aabbcc\ncursor-color = #ffeedd\n");
    let mut sections = String::from(
        "[colors.primary]\nbackground = \"#112233\"\nforeground = \"#aabbcc\"\n[colors.cursor]\ncursor = \"#ffeedd\"\n[colors.normal]\n",
    );
    let mut bright = String::from("[colors.bright]\n");
    let mut lists = String::from(
        "[colors]\nforeground = \"#aabbcc\"\nbackground = \"#112233\"\ncursor_bg = \"#ffeedd\"\n",
    );
    let mut ansi = Vec::new();
    let mut brights = Vec::new();
    let mut plist = String::from("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>\n");
    let pl = |name: &str, c: (u8, u8, u8)| {
        format!(
            "<key>{name}</key><dict><key>Red Component</key><real>{}</real><key>Green Component</key><real>{}</real><key>Blue Component</key><real>{}</real></dict>\n",
            c.0 as f64 / 255.0,
            c.1 as f64 / 255.0,
            c.2 as f64 / 255.0
        )
    };
    plist += &pl("Foreground Color", (0xaa, 0xbb, 0xcc));
    plist += &pl("Background Color", (0x11, 0x22, 0x33));
    plist += &pl("Cursor Color", (0xff, 0xee, 0xdd));
    for i in 0..16 {
        let h = hexc(palette(i));
        space += &format!("color{i} {h}\n");
        equals += &format!("palette = {i}={h}\n");
        if i < 8 {
            sections += &format!("{} = \"{h}\"\n", BASIC[i]);
            ansi.push(format!("\"{h}\""));
        } else {
            bright += &format!("{} = \"{h}\"\n", BASIC[i - 8]);
            brights.push(format!("\"{h}\""));
        }
        plist += &pl(&format!("Ansi {i} Color"), palette(i));
    }
    sections += &bright;
    lists += &format!(
        "ansi = [{}]\nbrights = [{}]\n",
        ansi.join(", "),
        brights.join(", ")
    );
    plist += "</dict></plist>\n";
    vec![
        ("space-conf", space),
        ("equals-conf", equals),
        ("toml-sections", sections),
        ("toml-lists", lists),
        ("plist", plist),
    ]
}

#[test]
fn theme_files_of_five_shapes_map_to_the_same_colours() {
    let r = rt();
    for (fmt, text) in fixtures() {
        let v = ok(&r, "theme.import", json!({"text": text}));
        assert_eq!(v["format"], fmt);
        let t = &v["theme"];
        assert_eq!(t["foreground"], json!([0xaa, 0xbb, 0xcc]), "{fmt}");
        assert_eq!(t["background"], json!([0x11, 0x22, 0x33]), "{fmt}");
        assert_eq!(t["cursor"], json!([0xff, 0xee, 0xdd]), "{fmt}");
        for i in 0..16 {
            let c = palette(i);
            assert_eq!(t["ansi"][i], json!([c.0, c.1, c.2]), "{fmt} ansi {i}");
        }
        assert!(
            v["warnings"].as_array().unwrap().is_empty(),
            "{fmt}: {}",
            v["warnings"]
        );
    }
    // Gaps are filled from the dark theme and reported, never silently.
    let v = ok(
        &r,
        "theme.import",
        json!({"text": "foreground #ffffff\nbackground #000000\ncolor1 #ff0000\n"}),
    );
    assert_eq!(v["theme"]["ansi"][1], json!([255, 0, 0]));
    let w = v["warnings"].to_string();
    assert!(w.contains("ansi 0") && w.contains("cursor"), "{w}");
    // Bad colours, unknown formats, empty and oversize input are refused or reported.
    let v = ok(
        &r,
        "theme.import",
        json!({"text": "foreground #zzzzzz\nbackground #000000\n"}),
    );
    assert!(v["warnings"].to_string().contains("not a #rrggbb"));
    assert_eq!(
        code(&r, "theme.import", json!({"text": "hello world"})),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "theme.import",
            json!({"text": "# nothing\nfont_size 12\ncolor1\n", "format": "space-conf"})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(&r, "theme.import", json!({"text": "x".repeat(70_000)})),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "theme.import",
            json!({"text": "background #000000", "format": "nope"})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "theme.import",
            json!({"text": fixtures()[0].1.clone(), "save": true})
        ),
        "invalid_params"
    );
}

#[test]
fn themes_save_preview_revert_apply_and_follow_the_appearance() {
    let dir = std::env::temp_dir().join(format!("syfin-{}-themes", std::process::id()));
    let _ = common::remove_own(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let r = Runtime::with_state(Some(dir.join("layout.json")));
    let text = fixtures().remove(1).1 + "palette = 0xff=#123456\n";
    let saved = ok(
        &r,
        "theme.import",
        json!({"text": text, "save": true, "name": "ocean"}),
    );
    assert_eq!(saved["saved"]["name"], "ocean");
    assert_eq!(
        code(
            &r,
            "theme.import",
            json!({"text": text, "save": true, "name": "../x"})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "theme.import",
            json!({"text": text, "save": true, "name": "dark"})
        ),
        "invalid_params"
    );
    assert_eq!(ok(&r, "theme.list", json!({}))["saved"], json!(["ocean"]));
    // Preview shows without saving; revert restores the theme in force.
    let before = ok(&r, "theme.resolve", json!({}))["theme"].clone();
    ok(&r, "theme.preview", json!({"name": "ocean"}));
    assert!(events(&r, "theme.preview").len() == 1);
    assert_eq!(ok(&r, "theme.resolve", json!({}))["theme"], saved["theme"]);
    assert_eq!(
        ok(&r, "settings.get", json!({"key": "term.theme"}))["value"],
        "app",
        "nothing saved"
    );
    let rv = ok(&r, "theme.revert", json!({}));
    assert_eq!(
        (rv["reverted"].as_bool(), &rv["theme"]),
        (Some(true), &before)
    );
    assert_eq!(ok(&r, "theme.revert", json!({}))["reverted"], false);
    assert_eq!(
        code(&r, "theme.preview", json!({"name": "missing"})),
        "not_found"
    );
    assert_eq!(code(&r, "theme.preview", json!({})), "invalid_params");
    assert_eq!(
        code(
            &r,
            "theme.preview",
            json!({"theme": {"foreground": [1, 2, 3]}})
        ),
        "invalid_params"
    );
    // Auto mode picks per appearance; fixed ignores it (a pinned built-in theme, not the app
    // theme, which follows the appearance by itself).
    ok(
        &r,
        "settings.set",
        json!({"key": "term.theme", "value": "graphite"}),
    );
    ok(
        &r,
        "settings.set",
        json!({"key": "term.theme_dark", "value": "ocean"}),
    );
    // The default name `light` means the app theme; a deliberate name overrides it.
    ok(
        &r,
        "settings.set",
        json!({"key": "term.theme_light", "value": "porcelain"}),
    );
    let bg = |r: &Arc<Runtime>, a: &str| {
        ok(r, "theme.resolve", json!({"appearance": a}))["theme"]["background"].clone()
    };
    assert_eq!(bg(&r, "dark"), bg(&r, "light"), "fixed mode");
    ok(
        &r,
        "settings.set",
        json!({"key": "term.theme_mode", "value": "auto"}),
    );
    assert_eq!(bg(&r, "dark"), json!([0x11, 0x22, 0x33]));
    assert_eq!(bg(&r, "light"), json!([255, 255, 255]));
    assert_eq!(
        code(&r, "theme.resolve", json!({"appearance": "dim"})),
        "invalid_params"
    );
    // Apply makes a saved theme the chosen one by file, a built-in by name.
    ok(&r, "theme.apply", json!({"name": "ocean"}));
    assert!(
        ok(&r, "settings.get", json!({"key": "term.theme_file"}))["value"]
            .as_str()
            .unwrap()
            .ends_with("ocean.json")
    );
    // The older name `light` asks for the light colours, pinned under their current name.
    ok(&r, "theme.apply", json!({"name": "light"}));
    assert_eq!(
        ok(&r, "settings.get", json!({"key": "term.theme_file"}))["value"],
        ""
    );
    assert_eq!(
        ok(&r, "settings.get", json!({"key": "term.theme"}))["value"],
        "porcelain"
    );
    assert_eq!(
        ok(&r, "settings.get", json!({"key": "term.theme_mode"}))["value"],
        "fixed"
    );
    assert_eq!(
        code(&r, "theme.apply", json!({"name": "ghost"})),
        "not_found"
    );
}

// ---- ACT-024/033: settings search, scope, per-value and section reset ----------------------

#[test]
fn settings_are_searchable_scoped_deep_linked_and_resettable() {
    let r = rt();
    let all = ok(&r, "settings.list", json!({}));
    assert!(
        all.as_array()
            .unwrap()
            .iter()
            .all(|x| x["deep_link"] == format!("settings:{}", x["key"].as_str().unwrap()))
    );
    // Search ranks key matches first and finds description words.
    let f = ok(&r, "settings.list", json!({"query": "font"}));
    assert!(f[0]["key"].as_str().unwrap().contains("font"), "{f}");
    assert!(
        f.as_array()
            .unwrap()
            .iter()
            .any(|x| x["key"] == "term.font_family"),
        "{f}"
    );
    let by_desc = ok(&r, "settings.list", json!({"query": "undo"}));
    assert_eq!(by_desc[0]["key"], "mux.undo_close_secs");
    assert_eq!(
        ok(&r, "settings.list", json!({"query": "qqqzzz"}))
            .as_array()
            .unwrap()
            .len(),
        0
    );
    let sec = ok(&r, "settings.list", json!({"section": "keys"}));
    assert!(
        sec.as_array()
            .unwrap()
            .iter()
            .all(|x| x["section"] == "keys")
            && sec.as_array().unwrap().len() >= 3
    );
    // Scope tells a client what only it sees and what everyone shares.
    assert_eq!(
        ok(&r, "settings.get", json!({"key": "term.font_size"}))["scope"],
        "client"
    );
    assert_eq!(
        ok(&r, "settings.get", json!({"key": "clipboard.remote_write"}))["scope"],
        "shared"
    );
    // A client-scoped value can be one client's own; a shared one cannot.
    ok(
        &r,
        "settings.set",
        json!({"key": "term.font_size", "value": 18, "client": "laptop"}),
    );
    let mine = ok(
        &r,
        "settings.get",
        json!({"key": "term.font_size", "client": "laptop"}),
    );
    assert_eq!(
        (mine["value"].as_i64(), mine["source"].as_str()),
        (Some(18), Some("client"))
    );
    let other = ok(
        &r,
        "settings.get",
        json!({"key": "term.font_size", "client": "phone"}),
    );
    assert_eq!(
        (other["value"].as_i64(), other["source"].as_str()),
        (Some(14), Some("default"))
    );
    assert_eq!(
        code(
            &r,
            "settings.set",
            json!({"key": "clipboard.remote_write", "value": true, "client": "laptop"})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "settings.set",
            json!({"key": "term.font_size", "value": 500, "client": "laptop"})
        ),
        "invalid_params"
    );
    ok(
        &r,
        "settings.set",
        json!({"key": "term.font_size", "value": 16}),
    );
    assert_eq!(
        ok(
            &r,
            "settings.get",
            json!({"key": "term.font_size", "client": "phone"})
        )["source"],
        "shared"
    );
    assert_eq!(
        ok(
            &r,
            "settings.get",
            json!({"key": "term.font_size", "client": "laptop"})
        )["value"],
        18
    );
    // `changed` finds what differs from defaults; resets are per value, per section, or all.
    ok(
        &r,
        "settings.set",
        json!({"key": "keys.repeat_ms", "value": 100}),
    );
    let ch: Vec<String> = ok(&r, "settings.list", json!({"changed": true}))
        .as_array()
        .unwrap()
        .iter()
        .map(|x| s(&x["key"]))
        .collect();
    assert!(ch.contains(&"term.font_size".to_string()));
    assert!(ch.contains(&"keys.repeat_ms".to_string()));
    ok(
        &r,
        "settings.reset",
        json!({"key": "term.font_size", "client": "laptop"}),
    );
    assert_eq!(
        ok(
            &r,
            "settings.get",
            json!({"key": "term.font_size", "client": "laptop"})
        )["value"],
        16
    );
    assert_eq!(
        code(&r, "settings.reset", json!({"section": "keys"})),
        "confirmation_required"
    );
    ok(
        &r,
        "settings.reset",
        json!({"section": "keys", "confirm": true}),
    );
    assert_eq!(
        ok(&r, "settings.get", json!({"key": "keys.repeat_ms"}))["changed"],
        false
    );
    assert_eq!(
        code(
            &r,
            "settings.reset",
            json!({"section": "nope", "confirm": true})
        ),
        "not_found"
    );
    assert_eq!(
        code(
            &r,
            "settings.reset",
            json!({"key": "keys.repeat_ms", "all": true})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(&r, "settings.reset", json!({"all": true})),
        "confirmation_required"
    );
    ok(&r, "settings.reset", json!({"all": true, "confirm": true}));
    assert!(
        ok(&r, "settings.list", json!({"changed": true}))
            .as_array()
            .unwrap()
            .is_empty()
    );
}

// ---- ACT-026/027/028: alerts ---------------------------------------------------------------

fn agent(r: &Arc<Runtime>, name: &str, parent: Option<&str>) {
    ok(
        r,
        "agent.start",
        json!({"name": name, "kind": "custom", "argv": SLEEP, "parent": parent, "workspace": null}),
    );
}
fn say(r: &Arc<Runtime>, name: &str, state: &str, seq: u64) {
    ok(
        r,
        "agent.report",
        json!({"agent": name, "state": state, "seq": seq}),
    );
    ok(r, "agent.get", json!({"agent": name})); // state changes are announced when read
}
fn alerts(r: &Arc<Runtime>) -> Vec<Value> {
    ok(r, "alert.list", json!({}))["alerts"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn alerts_follow_policy_mute_subagents_focus_duplicates_and_unread() {
    let r = rt();
    agent(&r, "worker", None);
    agent(&r, "kid", Some("worker"));
    // A blocked agent raises one alert with sound, position and a click target.
    say(&r, "worker", "blocked", 1);
    let a = alerts(&r);
    assert_eq!(a.len(), 1, "{a:?}");
    assert_eq!(
        (
            a[0]["kind"].as_str(),
            a[0]["sound"].as_str(),
            a[0]["position"].as_str()
        ),
        (Some("request"), Some("ping"), Some("top_right"))
    );
    assert_eq!(a[0]["target"]["agent"], "worker");
    assert!(a[0]["target"]["session"].is_string());
    assert_eq!(a[0]["unread"], true);
    // The same news again is a duplicate; only a state change in between makes it new.
    // The same announcement arriving twice (a re-sent event) is held back as a duplicate.
    r.emit(
        "agent.state",
        json!({"agent": "worker", "state": "blocked"}),
    );
    assert_eq!(alerts(&r).len(), 1);
    say(&r, "worker", "working", 3);
    say(&r, "worker", "done", 4);
    let a = alerts(&r);
    assert_eq!(a.len(), 2);
    assert_eq!(
        (a[0]["kind"].as_str(), a[0]["sound"].as_str()),
        (Some("done"), Some("chime")),
        "distinct sounds"
    );
    // Sub-agents are quiet unless asked.
    say(&r, "kid", "done", 1);
    assert_eq!(alerts(&r).len(), 2);
    ok(
        &r,
        "settings.set",
        json!({"key": "notify.subagents", "value": "show"}),
    );
    say(&r, "kid", "working", 2);
    say(&r, "kid", "done", 3);
    assert_eq!(alerts(&r).len(), 3);
    // Muted agents are quiet, and un-muting restores them.
    ok(&r, "alert.mute", json!({"agent": "worker", "muted": true}));
    say(&r, "worker", "working", 5);
    say(&r, "worker", "blocked", 6);
    assert_eq!(alerts(&r).len(), 3);
    assert_eq!(
        code(
            &r,
            "alert.mute",
            json!({"agent": "Bad Name", "muted": true})
        ),
        "invalid_params"
    );
    ok(&r, "alert.mute", json!({"agent": "worker", "muted": false}));
    say(&r, "worker", "working", 7);
    // Unread stays unread until acknowledged; acknowledging is explicit and exact.
    assert_eq!(ok(&r, "alert.list", json!({"unread": true}))["unread"], 3);
    let first = s(&alerts(&r)[2]["id"]);
    assert_eq!(ok(&r, "alert.ack", json!({"id": first}))["acked"], 1);
    assert_eq!(ok(&r, "alert.ack", json!({"agent": "worker"}))["acked"], 1);
    assert_eq!(code(&r, "alert.ack", json!({})), "invalid_params");
    assert_eq!(code(&r, "alert.ack", json!({"id": "n999"})), "not_found");
    assert_eq!(ok(&r, "alert.ack", json!({"all": true}))["acked"], 1);
    assert_eq!(
        ok(&r, "alert.list", json!({"unread": true}))["alerts"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert!(!events(&r, "alert.cleared").is_empty());
    let cfg = ok(&r, "alert.config", json!({}));
    assert_eq!(cfg["held_back"]["subagent"], 1);
    assert_eq!(cfg["held_back"]["muted"], 1);
    assert_eq!(cfg["held_back"]["duplicate"], 1);
    // The channel can turn everything off.
    ok(
        &r,
        "settings.set",
        json!({"key": "notify.channel", "value": "off"}),
    );
    say(&r, "worker", "blocked", 8);
    assert_eq!(alerts(&r).len(), 3);
    assert_eq!(
        ok(&r, "alert.config", json!({}))["held_back"]["channel_off"],
        1
    );
}

#[test]
fn an_agent_in_a_tab_someone_is_looking_at_does_not_raise_alerts() {
    let r = rt();
    let ws = workspace(&r, "w");
    let (tab_id, pane, _) = tab(&r, &ws, "t");
    ok(
        &r,
        "agent.start",
        json!({"name": "seen", "kind": "custom", "argv": SLEEP, "workspace": ws}),
    );
    // Find the agent's own tab: the one holding its pane.
    let l = ok(&r, "layout.get", json!({}));
    let agent_tab = s(&l["model"]["workspaces"][0]["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] != tab_id.as_str())
        .unwrap_or(&json!({"id": tab_id}))["id"]);
    ok(
        &r,
        "alert.focus",
        json!({"client": "laptop", "tab": agent_tab}),
    );
    say(&r, "seen", "blocked", 1);
    assert!(alerts(&r).is_empty(), "looking at it: nothing raised");
    assert_eq!(ok(&r, "alert.config", json!({}))["held_back"]["focused"], 1);
    // Looking away makes the next news an alert; looking back acknowledges it.
    ok(&r, "alert.focus", json!({"client": "laptop"}));
    say(&r, "seen", "working", 2);
    say(&r, "seen", "done", 3);
    assert_eq!(alerts(&r).len(), 1);
    assert_eq!(alerts(&r)[0]["tab"], agent_tab.as_str());
    ok(
        &r,
        "alert.focus",
        json!({"client": "laptop", "tab": agent_tab}),
    );
    assert_eq!(ok(&r, "alert.list", json!({}))["unread"], 0);
    assert_eq!(
        code(&r, "alert.focus", json!({"client": ""})),
        "invalid_params"
    );
    let _ = pane;
}

#[test]
fn approval_requests_raise_alerts_but_picks_and_prompts_do_not() {
    let r = rt();
    req(&r, json!({"kind": "pick", "title": "x", "options": ["a"]}));
    req(&r, json!({"kind": "prompt", "title": "x"}));
    assert!(alerts(&r).is_empty());
    let id = req(&r, json!({"kind": "approve", "title": "Run it?\u{1b}[2J"}));
    let a = alerts(&r);
    assert_eq!(
        (a[0]["kind"].as_str(), a[0]["request"].as_str()),
        (Some("request"), Some(id.as_str()))
    );
    assert!(!a[0]["line"].as_str().unwrap().contains('\u{1b}'));
}

#[test]
fn agent_state_has_text_and_shape_never_colour_alone_and_tabs_roll_up() {
    let r = rt();
    let ws = workspace(&r, "w");
    ok(
        &r,
        "agent.start",
        json!({"name": "a", "kind": "custom", "argv": SLEEP, "workspace": ws}),
    );
    ok(
        &r,
        "agent.start",
        json!({"name": "b", "kind": "custom", "argv": SLEEP, "workspace": ws}),
    );
    say(&r, "a", "working", 1);
    let g = ok(&r, "agent.get", json!({"agent": "a"}));
    assert_eq!(
        (
            g["indicator"]["text"].as_str(),
            g["indicator"]["shape"].as_str()
        ),
        (Some("working"), Some("dots"))
    );
    ok(
        &r,
        "settings.set",
        json!({"key": "term.animations", "value": false}),
    );
    assert_eq!(
        ok(&r, "agent.get", json!({"agent": "a"}))["indicator"]["animated"],
        false,
        "animation can be off"
    );
    ok(
        &r,
        "settings.set",
        json!({"key": "term.animations", "value": true}),
    );
    assert_eq!(
        ok(&r, "agent.get", json!({"agent": "a"}))["indicator"]["animated"],
        true
    );
    ok(
        &r,
        "settings.set",
        json!({"key": "term.reduced_motion", "value": true}),
    );
    assert_eq!(
        ok(&r, "agent.get", json!({"agent": "a"}))["indicator"]["animated"],
        false,
        "reduced motion wins"
    );
    say(&r, "b", "blocked", 1);
    let b = ok(&r, "agent.get", json!({"agent": "b"}));
    assert_eq!(
        (
            b["indicator"]["text"].as_str(),
            b["indicator"]["shape"].as_str()
        ),
        (Some("needs you"), Some("diamond"))
    );
    // Every state has its own shape, so no two are told apart by colour alone.
    let mut shapes = std::collections::HashSet::new();
    for st in ["idle", "working", "blocked", "done"] {
        say(&r, "b", st, 10 + shapes.len() as u64);
        shapes.insert(s(
            &ok(&r, "agent.get", json!({"agent": "b"}))["indicator"]["shape"]
        ));
    }
    assert_eq!(shapes.len(), 4);
    say(&r, "b", "blocked", 99);
    ok(&r, "alert.mute", json!({"agent": "a", "muted": true}));
    let tabs = ok(&r, "alert.tabs", json!({}));
    let t = tabs
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["agents"].as_array().unwrap().len() == 1)
        .expect("each agent has its own tab");
    assert!(tabs.as_array().unwrap().len() >= 2);
    let blocked = tabs
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["state"] == "blocked")
        .unwrap();
    assert_eq!(blocked["blocked"], 1);
    assert_eq!(blocked["indicator"]["shape"], "diamond");
    assert!(tabs.to_string().contains("\"muted\":true"));
    let _ = t;
}

// ---- MUX layout: autobalance, neighbours, previews, reveal, lookups ----------------

fn rect_of(r: &Arc<Runtime>, tab: &str, pane: &str) -> Vec<f64> {
    ok(r, "layout.get", json!({}))["rects"][tab]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["pane"] == pane)
        .unwrap()["rect"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect()
}

#[test]
fn autobalance_nudge_splits_in_four_directions_previews_and_neighbours() {
    let r = rt();
    let ws = workspace(&r, "w");
    let (t, a, _) = tab(&r, &ws, "t");
    let b = split(&r, &a, "right");
    ok(&r, "pane.resize", json!({"pane": a, "ratio": 0.2}));
    ok(&r, "tab.autobalance", json!({"tab": t, "on": true}));
    assert!(
        (rect_of(&r, &t, &a)[2] - 0.5).abs() < 1e-6,
        "turning it on evens the tab"
    );
    let c = split(&r, &b, "down");
    let left = rect_of(&r, &t, &a);
    assert!((left[2] - 0.5).abs() < 1e-6, "{left:?}");
    ok(&r, "pane.resize", json!({"pane": a, "ratio": 0.3}));
    assert!(
        (rect_of(&r, &t, &a)[2] - 0.3).abs() < 1e-6,
        "an explicit resize is respected until the next change"
    );
    ok(&r, "pane.close", json!({"pane": c, "confirm": true}));
    assert!(
        (rect_of(&r, &t, &a)[2] - 0.5).abs() < 1e-6,
        "closing a pane evens it again"
    );
    ok(&r, "tab.autobalance", json!({"tab": t, "on": false}));
    ok(&r, "pane.resize", json!({"pane": a, "ratio": 0.3}));
    let d = split(&r, &b, "down");
    assert!(
        (rect_of(&r, &t, &a)[2] - 0.3).abs() < 1e-6,
        "off: ratios stay"
    );
    // Neighbours and edges by stable ids.
    let n = ok(&r, "pane.neighbors", json!({"pane": a}));
    assert_eq!(
        n["neighbors"]["right"],
        json!([b.clone(), d.clone()])
            .as_array()
            .map(|v| json!(v))
            .unwrap_or_default()
    );
    assert_eq!(
        n["on_edge"],
        json!({"left": true, "top": true, "right": false, "bottom": true})
    );
    assert_eq!(
        ok(&r, "pane.neighbors", json!({"pane": d}))["neighbors"]["up"],
        json!([b.clone()])
    );
    // Nudge swaps with the neighbour; both keep their sessions.
    let sess = |r: &Arc<Runtime>, p: &str| {
        s(&ok(r, "layout.get", json!({}))["model"]["panes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == p)
            .unwrap()["session"])
    };
    let (sa, sb) = (sess(&r, &a), sess(&r, &b));
    let x_before = rect_of(&r, &t, &a)[0];
    let other =
        ok(&r, "pane.nudge", json!({"pane": a, "direction": "right"}))["swapped_with"].clone();
    assert!(other == b.as_str() || other == d.as_str());
    assert!(rect_of(&r, &t, &a)[0] > x_before);
    assert_eq!((sess(&r, &a), sess(&r, &b)), (sa, sb));
    assert_eq!(tab_json(&r, &t)["focus"], a);
    assert_eq!(
        code(&r, "pane.nudge", json!({"pane": a, "direction": "up"})),
        "invalid_params"
    );
    // Left and up splits put the new pane first and the existing pane keeps its share.
    let l = s(&ok(
        &r,
        "pane.split",
        json!({"pane": d, "dir": "left", "argv": SLEEP, "ratio": 0.7}),
    )["pane"]);
    assert!(rect_of(&r, &t, &l)[0] < rect_of(&r, &t, &d)[0]);
    let u = s(&ok(
        &r,
        "pane.split",
        json!({"pane": d, "dir": "up", "argv": SLEEP}),
    )["pane"]);
    assert!(rect_of(&r, &t, &u)[1] < rect_of(&r, &t, &d)[1]);
    assert_eq!(
        code(&r, "pane.split", json!({"pane": d, "dir": "sideways"})),
        "invalid_params"
    );
    // A preview shows both rectangles and opens nothing.
    let count = ok(&r, "session.list", json!({})).as_array().unwrap().len();
    let pv = ok(
        &r,
        "pane.split_preview",
        json!({"pane": d, "dir": "down", "ratio": 0.25}),
    );
    assert_eq!(
        pv["existing"][3].as_f64().unwrap() * 4.0,
        rect_of(&r, &t, &d)[3]
    );
    assert_eq!(
        ok(&r, "session.list", json!({})).as_array().unwrap().len(),
        count
    );
    ok(
        &r,
        "pane.split_preselect",
        json!({"tab": t, "dir": "right"}),
    );
    let pv = ok(&r, "pane.split_preview", json!({"pane": d}));
    assert_eq!(
        (pv["dir"].as_str(), pv["from_preselect"].as_bool()),
        (Some("right"), Some(true))
    );
}

#[test]
fn reveal_lists_and_workspace_defaults_work_without_stealing_focus() {
    let dir = common::unique_dir("wsd");
    let r = rt();
    let w1 = workspace(&r, "one");
    let w2 = s(&ok(
        &r,
        "workspace.create",
        json!({"name": "two", "cwd": dir.to_str().unwrap(), "env": {"SEYAL_TEST_X": "hello"}}),
    )["workspace"]);
    let l = ok(&r, "workspace.list", json!({}));
    assert_eq!(
        l[0]["active"], true,
        "creating a second workspace leaves focus alone"
    );
    assert_eq!(l[1]["cwd"], dir.to_str().unwrap());
    assert_eq!(l[1]["env_keys"], json!(["SEYAL_TEST_X"]));
    let third = ok(
        &r,
        "workspace.create",
        json!({"name": "three", "focus": true}),
    );
    assert_eq!(third["focused"], true);
    assert_eq!(
        ok(&r, "workspace.get", json!({"workspace": w1}))["workspace"]["active"],
        false
    );
    ok(
        &r,
        "workspace.rename",
        json!({"workspace": w2, "name": "renamed"}),
    );
    assert_eq!(
        ok(&r, "workspace.get", json!({"workspace": w2}))["workspace"]["name"],
        "renamed"
    );
    assert_eq!(
        code(&r, "workspace.rename", json!({"workspace": w2, "name": ""})),
        "invalid_params"
    );
    assert_eq!(
        code(&r, "workspace.get", json!({"workspace": "w404"})),
        "not_found"
    );
    // A shell started in it has the directory and the variables; bad environments are refused.
    let t = ok(
        &r,
        "tab.create",
        json!({"workspace": w2, "argv": ["/bin/sh", "-c", "pwd; echo x=$SEYAL_TEST_X; sleep 30"]}),
    );
    wait_text(&r, &s(&t["session"]), "x=hello");
    assert!(
        ok(&r, "session.read", json!({"session": t["session"]}))["text"]
            .as_str()
            .unwrap()
            .contains(dir.file_name().unwrap().to_str().unwrap())
    );
    for bad in [
        json!({"PATH": "/x"}),
        json!({"LD_PRELOAD": "/x"}),
        json!({"SEYAL_SOCKET": "/x"}),
        json!({"A B": "x"}),
        json!({"A": "x\0y"}),
    ] {
        assert_eq!(
            code(
                &r,
                "workspace.defaults",
                json!({"workspace": w2, "env": bad})
            ),
            "invalid_params",
            "{bad}"
        );
    }
    assert_eq!(
        code(
            &r,
            "workspace.defaults",
            json!({"workspace": w2, "cwd": "relative"})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "workspace.create",
            json!({"name": "x", "cwd": "/no/such/dir"})
        ),
        "invalid_params"
    );
    // Tab lookups.
    let tabs = ok(&r, "tab.list", json!({"workspace": w2}));
    assert_eq!(tabs.as_array().unwrap().len(), 1);
    assert_eq!(
        ok(&r, "tab.get", json!({"tab": t["tab"]}))["tab"]["panes"],
        json!([t["pane"]])
    );
    assert_eq!(code(&r, "tab.get", json!({"tab": "t404"})), "not_found");
    assert_eq!(
        code(&r, "tab.list", json!({"workspace": "w404"})),
        "not_found"
    );
    // Reveal unzooms and switches to the target workspace and tab.
    let (t1, a, _) = tab(&r, &w1, "t1");
    let b = split(&r, &a, "right");
    let c = split(&r, &b, "down");
    ok(&r, "pane.zoom", json!({"pane": a, "on": true}));
    ok(&r, "workspace.activate", json!({"workspace": w2}));
    let rv = ok(&r, "pane.reveal", json!({"pane": c}));
    assert_eq!(rv["unzoomed"], true);
    assert_eq!(active_tab(&r), t1);
    assert_eq!(tab_json(&r, &t1)["focus"], c);
    assert_eq!(
        code(&r, "pane.reveal", json!({"pane": "p404"})),
        "not_found"
    );
    // Closing a workspace can keep its processes.
    let sid = s(&t["session"]);
    let closed = ok(
        &r,
        "workspace.close",
        json!({"workspace": w2, "confirm": true, "keep_sessions": true}),
    );
    assert_eq!(closed["kept_sessions"], json!([sid.clone()]));
    assert!(r.call("session.read", json!({"session": sid})).is_ok());
}

#[test]
fn zoom_follows_the_focus_policy_and_remembers_who_zoomed() {
    let r = rt();
    let ws = workspace(&r, "w");
    let (t, a, _) = tab(&r, &ws, "t");
    let b = split(&r, &a, "right");
    ok(&r, "pane.zoom", json!({"pane": a, "on": true}));
    assert_eq!(tab_json(&r, &t)["zoomed"], a);
    // Default: focusing another pane shows the layout again.
    assert_eq!(
        ok(&r, "pane.focus", json!({"pane": b}))["zoomed"],
        Value::Null
    );
    ok(
        &r,
        "settings.set",
        json!({"key": "mux.zoom_focus", "value": "follow"}),
    );
    ok(&r, "pane.zoom", json!({"pane": a, "on": true}));
    assert_eq!(
        ok(&r, "pane.focus", json!({"pane": b}))["zoomed"],
        b,
        "the zoom moves with focus"
    );
    ok(
        &r,
        "settings.set",
        json!({"key": "mux.zoom_focus", "value": "keep"}),
    );
    assert_eq!(
        ok(&r, "pane.focus", json!({"pane": a}))["zoomed"],
        b,
        "kept: the zoom stays"
    );
    assert_eq!(tab_json(&r, &t)["focus"], a);
    // The zoom owner is the client that asked, and anyone may undo it.
    let (rr, cl) = (r.clone(), "laptop");
    seyal_core::runtime::state::with_ctx(json!({"client": cl, "origin": "socket"}), || {
        ok(&rr, "pane.zoom", json!({"pane": b, "on": false}));
        ok(&rr, "pane.zoom", json!({"pane": a, "on": true}));
    });
    assert_eq!(ok(&r, "tab.get", json!({"tab": t}))["zoomed_by"], "laptop");
    ok(&r, "pane.zoom", json!({"pane": a, "on": false}));
    assert_eq!(
        ok(&r, "tab.get", json!({"tab": t}))["zoomed_by"],
        Value::Null
    );
}

#[test]
fn percent_presets_report_the_actual_size_and_shells_inherit_directories_on_request() {
    let r = rt();
    let ws = workspace(&r, "w");
    let (t, a, sa) = tab(&r, &ws, "t");
    let _b = split(&r, &a, "right");
    let v = ok(
        &r,
        "pane.resize_percent",
        json!({"pane": a, "preset": "third", "available_cells": 120}),
    );
    assert_eq!(
        (
            v["requested_percent"].as_i64(),
            v["actual_percent"].as_f64(),
            v["cells"].as_i64(),
            v["constrained"].as_bool()
        ),
        (Some(33), Some(33.0), Some(40), Some(false))
    );
    let v = ok(
        &r,
        "pane.resize_percent",
        json!({"pane": a, "percent": 5, "available_cells": 100, "min_cells": 20}),
    );
    assert_eq!(
        (
            v["constrained"].as_bool(),
            v["actual_percent"].as_f64(),
            v["cells"].as_i64()
        ),
        (Some(true), Some(20.0), Some(20))
    );
    assert_eq!(
        code(
            &r,
            "pane.resize_percent",
            json!({"pane": a, "available_cells": 100})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "pane.resize_percent",
            json!({"pane": a, "preset": "fifth", "available_cells": 100})
        ),
        "invalid_params"
    );
    let _ = (t, sa);
    // The shell is in a directory and reports it (OSC 7); with mux.cwd_inherit=source a split
    // starts where the process is (what it reports is not trusted).
    let dir = common::unique_dir("inh");
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let script = format!(
        "cd {d} && printf '\\033]7;file://localhost{d}\\007'; echo reported; sleep 60",
        d = dir.display()
    );
    let t2 = ok(
        &r,
        "tab.create",
        json!({"workspace": ws, "argv": ["/bin/sh", "-c", script]}),
    );
    wait_text(&r, &s(&t2["session"]), "reported");
    let p2 = s(&t2["pane"]);
    let cwd_of = |r: &Arc<Runtime>, pane: &str| -> String {
        let sid = s(&ok(r, "layout.get", json!({}))["model"]["panes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == pane)
            .unwrap()["session"]);
        ok(r, "session.screen", json!({"session": sid}))["cwd"]
            .as_str()
            .unwrap_or("")
            .to_string()
    };
    until("cwd reported", || cwd_of(&r, &p2) == dir.to_str().unwrap());
    // Inheriting is the default; turned off, a split starts where the shell would.
    ok(
        &r,
        "settings.set",
        json!({"key": "mux.cwd_inherit", "value": "none"}),
    );
    let plain = s(&ok(
        &r,
        "pane.split",
        json!({"pane": p2, "dir": "right", "argv": ["/bin/sh", "-c", "pwd; sleep 60"]}),
    )["session"]);
    thread::sleep(Duration::from_millis(300));
    assert!(
        !ok(&r, "session.read", json!({"session": plain}))["text"]
            .as_str()
            .unwrap()
            .contains(dir.file_name().unwrap().to_str().unwrap()),
        "mux.cwd_inherit=none: no inheritance"
    );
    ok(
        &r,
        "settings.set",
        json!({"key": "mux.cwd_inherit", "value": "source"}),
    );
    let inh = s(&ok(
        &r,
        "pane.split",
        json!({"pane": p2, "dir": "down", "argv": ["/bin/sh", "-c", "pwd; sleep 60"]}),
    )["session"]);
    wait_text(&r, &inh, dir.file_name().unwrap().to_str().unwrap());
    // An explicit directory wins; a bad one is refused.
    assert_eq!(
        code(
            &r,
            "pane.split",
            json!({"pane": p2, "dir": "down", "cwd": "/no/such"})
        ),
        "invalid_params"
    );
}

#[test]
fn pane_titles_come_from_manual_override_or_template_with_an_icon() {
    let r = rt();
    let ws = workspace(&r, "work");
    let t = ok(
        &r,
        "tab.create",
        json!({"workspace": ws, "name": "build", "argv": ["/bin/sh", "-c", "printf '\\033]0;compiling\\007'; echo ready; sleep 60"]}),
    );
    wait_text(&r, &s(&t["session"]), "ready");
    let pane = s(&t["pane"]);
    let title = |r: &Arc<Runtime>| ok(r, "pane.titles", json!({"tab": t["tab"]}))[0].clone();
    until("terminal title", || {
        title(&r)["terminal_title"] == "compiling"
    });
    assert_eq!(
        (title(&r)["title"].as_str(), title(&r)["source"].as_str()),
        (Some("compiling"), Some("template"))
    );
    ok(
        &r,
        "settings.set",
        json!({"key": "term.title_template", "value": "{workspace}/{tab}: {title} [{host}]"}),
    );
    assert_eq!(title(&r)["title"], "work/build: compiling [local]");
    ok(&r, "pane.title", json!({"pane": pane, "title": "mine"}));
    assert_eq!(
        (title(&r)["title"].as_str(), title(&r)["source"].as_str()),
        (Some("mine"), Some("manual"))
    );
    ok(&r, "pane.title", json!({"pane": pane}));
    assert_eq!(
        title(&r)["source"],
        "template",
        "reset goes back to the template"
    );
    ok(&r, "pane.icon", json!({"pane": pane, "icon": "⚙"}));
    assert_eq!(title(&r)["icon"], "⚙");
    ok(&r, "pane.icon", json!({"pane": pane}));
    assert!(title(&r)["icon"].is_null());
    assert_eq!(
        code(
            &r,
            "pane.icon",
            json!({"pane": pane, "icon": "waytoolongicon"})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(&r, "pane.icon", json!({"pane": pane, "icon": "a\u{1b}"})),
        "invalid_params"
    );
    ok(
        &r,
        "settings.set",
        json!({"key": "term.title_template", "value": "{nothing}"}),
    );
    assert_eq!(
        title(&r)["title"],
        "{nothing}",
        "unknown tokens stay visible rather than vanish"
    );
    ok(
        &r,
        "settings.set",
        json!({"key": "term.title_template", "value": " "}),
    );
    assert_eq!(title(&r)["source"], "none");
}

// ---- MUX-001/016/025/036/046 ---------------------------------------------------------------

fn daemon(rt: Arc<Runtime>, tag: &str) -> std::path::PathBuf {
    let sock = std::env::temp_dir().join(format!("syfin-{}-{tag}.sock", std::process::id()));
    let _ = std::fs::remove_file(&sock);
    let s2 = sock.clone();
    thread::spawn(move || {
        if let Err(e) = seyal_core::server::serve_with(rt, &s2, &[]) {
            eprintln!("serve: {e}");
        }
    });
    common::wait_ready(&sock);
    sock
}

#[test]
fn every_client_can_leave_and_a_new_one_reattaches_to_the_same_live_process() {
    let r = rt();
    let sock = daemon(r.clone(), "reattach");
    let counter = std::env::temp_dir().join(format!("syfin-{}-reattach-count", std::process::id()));
    let _ = std::fs::remove_file(&counter);
    let script = format!(
        "echo started >> {}; echo pid=$$; i=0; while :; do i=$((i+1)); echo tick-$i; sleep 0.2; done",
        counter.display()
    );
    let (session, pid_line) = {
        let mut c = seyal_core::client::Client::connect(&sock).unwrap();
        let w = c.call("workspace.create", json!({"name": "w"})).unwrap();
        let t = c
            .call(
                "tab.create",
                json!({"workspace": w["workspace"], "argv": ["/bin/sh", "-c", script]}),
            )
            .unwrap();
        let sid = s(&t["session"]);
        let got = c
            .call(
                "session.wait",
                json!({"session": sid, "contains": "tick-2", "timeout_ms": 15000}),
            )
            .unwrap();
        let text = got["text"].as_str().unwrap().to_string();
        let pid = text
            .lines()
            .find(|l| l.starts_with("pid="))
            .unwrap()
            .to_string();
        (sid, pid)
        // the client is dropped here: every client has gone
    };
    thread::sleep(Duration::from_millis(600));
    let mut c2 = seyal_core::client::Client::connect(&sock).unwrap();
    let layout = c2.call("layout.get", json!({})).unwrap();
    assert_eq!(
        layout["model"]["panes"][0]["session"],
        session.as_str(),
        "the same pane and session"
    );
    let later = c2
        .call(
            "session.wait",
            json!({"session": session, "contains": "tick-9", "timeout_ms": 15000}),
        )
        .unwrap();
    let text = later["text"].as_str().unwrap();
    assert!(
        text.contains(&pid_line),
        "same process, still the first screen: {text}"
    );
    assert!(
        text.contains("tick-1\n") || text.contains("tick-1 "),
        "output continued without a restart"
    );
    assert_eq!(
        std::fs::read_to_string(&counter).unwrap().lines().count(),
        1,
        "the command ran exactly once"
    );
}

#[test]
fn only_one_client_sizes_a_session_and_takeover_is_explicit() {
    let r = rt();
    let sock = daemon(r.clone(), "resize");
    let mut a = seyal_core::client::Client::connect(&sock).unwrap();
    let mut b = seyal_core::client::Client::connect(&sock).unwrap();
    let sid = s(&a.call("session.create", json!({"argv": SLEEP})).unwrap()["session"]);
    // No client id is passed: each connection's own identity is used.
    a.call(
        "session.resize",
        json!({"session": sid, "cols": 100, "rows": 30}),
    )
    .unwrap();
    let denied = b
        .call(
            "session.resize",
            json!({"session": sid, "cols": 60, "rows": 20}),
        )
        .unwrap_err()
        .to_string();
    assert!(denied.contains("resize_denied"), "{denied}");
    a.call(
        "session.resize",
        json!({"session": sid, "cols": 90, "rows": 28}),
    )
    .unwrap();
    until("resized", || {
        a.call("session.screen", json!({"session": sid})).unwrap()["cols"] == 90
    });
    // Two clients racing for a fresh session: exactly one wins, the size is one of theirs.
    let sid2 = s(&a.call("session.create", json!({"argv": SLEEP})).unwrap()["session"]);
    let results: Vec<_> = (0..2)
        .map(|i| {
            let sock = sock.clone();
            let sid2 = sid2.clone();
            thread::spawn(move || {
                let mut c = seyal_core::client::Client::connect(&sock).unwrap();
                c.call(
                    "session.resize",
                    json!({"session": sid2, "cols": 50 + i * 10, "rows": 20}),
                )
                .map(|_| 50 + i * 10)
            })
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|h| h.join().unwrap())
        .collect();
    assert_eq!(
        results.iter().filter(|x| x.is_ok()).count(),
        1,
        "{results:?}"
    );
    let won = *results.iter().find_map(|x| x.as_ref().ok()).unwrap();
    until("the winner's size", || {
        a.call("session.screen", json!({"session": sid2})).unwrap()["cols"] == won
    });
    // Takeover moves the authority; the previous owner is then refused.
    b.call(
        "session.resize_owner",
        json!({"session": sid, "takeover": true}),
    )
    .unwrap();
    b.call(
        "session.resize",
        json!({"session": sid, "cols": 70, "rows": 24}),
    )
    .unwrap();
    assert!(
        a.call(
            "session.resize",
            json!({"session": sid, "cols": 80, "rows": 24})
        )
        .unwrap_err()
        .to_string()
        .contains("resize_denied")
    );
}

#[test]
fn search_covers_titles_workspaces_previews_cwd_and_hosts() {
    let r = rt();
    let ws = workspace(&r, "deploys");
    let dir = std::env::temp_dir().join(format!("syfin-{}-search-dir-zzq", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let script = format!(
        "printf '\\033]7;file://localhost{}\\007'; echo PREVIEWWORD-42; sleep 60",
        dir.display()
    );
    let t = ok(
        &r,
        "tab.create",
        json!({"workspace": ws, "name": "shipping", "argv": ["/bin/sh", "-c", script]}),
    );
    wait_text(&r, &s(&t["session"]), "PREVIEWWORD");
    let other = split(&r, &s(&t["pane"]), "right");
    ok(
        &r,
        "pane.title",
        json!({"pane": other, "title": "hidden tools"}),
    );
    let find = |q: &str| ok(&r, "session.search", json!({"query": q}));
    until("cwd known", || {
        find("search-dir-zzq")["results"]
            .as_array()
            .is_some_and(|v| !v.is_empty())
    });
    let by_cwd = find("search-dir-zzq");
    assert_eq!(by_cwd["results"][0]["pane"], t["pane"]);
    assert_eq!(by_cwd["results"][0]["cwd"], dir.to_str().unwrap());
    assert!(
        find("previewword")["results"][0]["preview"]
            .as_str()
            .unwrap()
            .contains("PREVIEWWORD-42")
    );
    assert_eq!(
        find("deploys")["results"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x["kind"] == "pane")
            .count(),
        2,
        "by workspace name"
    );
    let tools = find("hidden tools");
    assert_eq!(tools["results"][0]["pane"], other);
    let rv = ok(&r, "pane.reveal", json!({"pane": other}));
    assert_eq!(rv["pane"], other);
    assert_eq!(tab_json(&r, &s(&t["tab"]))["focus"], other);
    // Remote hosts appear with their connection state next to local panes.
    let h = ok(
        &r,
        "host.add",
        json!({"label": "buildbox-zzq", "host": "buildbox.invalid"}),
    );
    let hits = find("buildbox-zzq");
    let host = hits["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "host")
        .expect("host result");
    assert_eq!(
        (
            host["host_id"].as_str(),
            host["state"].as_str(),
            host["stale"].as_bool()
        ),
        (h["host_id"].as_str(), Some("disconnected"), Some(true))
    );
    assert_eq!(find("deploys")["results"][0]["host"], "local");
}

#[test]
fn rotation_keeps_panes_and_balance_resets_every_ratio() {
    let r = rt();
    let ws = workspace(&r, "w");
    let (t, a, _) = tab(&r, &ws, "t");
    let b = split(&r, &a, "right");
    let c = split(&r, &b, "down");
    ok(&r, "tab.autobalance", json!({"tab": t, "on": false}));
    ok(&r, "pane.resize", json!({"pane": a, "ratio": 0.2}));
    ok(&r, "pane.resize", json!({"pane": b, "ratio": 0.7}));
    let sessions = ok(&r, "session.list", json!({}));
    ok(&r, "pane.rotate_split", json!({"pane": c}));
    assert_eq!(ok(&r, "session.list", json!({})), sessions);
    let root = tab_json(&r, &t)["root"].clone();
    assert!(
        root.to_string().contains("\"0.2") || root.to_string().contains("0.2"),
        "unrelated ratios survive rotation: {root}"
    );
    ok(&r, "pane.balance", json!({"tab": t}));
    fn ratios(n: &Value, out: &mut Vec<f64>) {
        if n["type"] == "split" {
            out.push(n["ratio"].as_f64().unwrap());
            ratios(&n["a"], out);
            ratios(&n["b"], out);
        }
    }
    let mut v = Vec::new();
    ratios(&tab_json(&r, &t)["root"], &mut v);
    // a | (b | c) after the rotation: the row of three is thirds, every ratio the equal share.
    assert_eq!(v.len(), 2);
    assert!(
        (v[0] - 1.0 / 3.0).abs() < 1e-6 && (v[1] - 0.5).abs() < 1e-6,
        "{v:?}"
    );
}

// ---- MUX-037/038/039/040/041/042/045 -------------------------------------------------------

#[test]
fn master_stack_follows_viewport_orientation_and_refuses_what_does_not_fit() {
    let r = rt();
    let ws = workspace(&r, "w");
    let (t, a, _) = tab(&r, &ws, "t");
    let b = split(&r, &a, "right");
    let c = split(&r, &b, "down");
    // Landscape: master on the left. A tall narrow viewport (portrait): master on top.
    let m = ok(
        &r,
        "layout.master_stack",
        json!({"tab": t, "ratio": 0.6, "cols": 160, "rows": 40}),
    );
    assert_eq!(m["orientation"], "left");
    assert!(rect_of(&r, &t, &a)[2] > 0.5 && rect_of(&r, &t, &b)[0] > 0.5);
    ok(&r, "layout.master_stack", json!({"tab": t, "ratio": 0.6}));
    assert_eq!(tab_json(&r, &t)["layout_mode"], "bsp");
    let m = ok(
        &r,
        "layout.master_stack",
        json!({"tab": t, "ratio": 0.6, "cols": 50, "rows": 60}),
    );
    assert_eq!(m["orientation"], "top");
    assert!(rect_of(&r, &t, &a)[3] > 0.5 && rect_of(&r, &t, &b)[1] > 0.5);
    // Changing the ratio keeps the orientation and still has to fit.
    ok(
        &r,
        "layout.master_stack",
        json!({"tab": t, "ratio": 0.7, "cols": 50, "rows": 60}),
    );
    assert!(rect_of(&r, &t, &a)[3] > 0.65);
    let e = r
        .call(
            "layout.master_stack",
            json!({"tab": t, "ratio": 0.8, "cols": 50, "rows": 20, "min_cells": 8}),
        )
        .unwrap_err();
    assert_eq!(e.code, "invalid_params", "{}", e.message);
    assert!(e.message.contains("below the minimum"), "{}", e.message);
    // Off again, then a layout that cannot fit is refused and nothing changes.
    ok(&r, "layout.master_stack", json!({"tab": t, "ratio": 0.7}));
    let before = tab_json(&r, &t)["root"].clone();
    assert_eq!(
        code(
            &r,
            "layout.master_stack",
            json!({"tab": t, "ratio": 0.6, "cols": 30, "rows": 12, "orientation": "left"})
        ),
        "invalid_params"
    );
    assert_eq!(tab_json(&r, &t)["root"], before);
    assert_eq!(
        code(
            &r,
            "layout.master_stack",
            json!({"tab": t, "ratio": 0.6, "cols": 80})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "layout.master_stack",
            json!({"tab": t, "ratio": 0.6, "cols": 80, "rows": 40, "orientation": "diagonal"})
        ),
        "invalid_params"
    );
    let _ = c;
}

#[test]
fn column_widths_cycle_through_configured_presets_and_offscreen_panes_stay_live() {
    let r = rt();
    let ws = workspace(&r, "w");
    let (t, a, _) = tab(&r, &ws, "t");
    let b = split(&r, &a, "right");
    let c = split(&r, &b, "right");
    ok(&r, "layout.columns", json!({"tab": t, "width": 0.5}));
    let w = |r: &Arc<Runtime>| {
        ok(r, "layout.columns.cycle", json!({"tab": t}))["width"]
            .as_f64()
            .unwrap()
    };
    assert!((w(&r) - 0.66).abs() < 1e-6);
    assert!((w(&r) - 1.0).abs() < 1e-6);
    assert!((w(&r) - 0.33).abs() < 1e-6, "wraps to the first preset");
    ok(
        &r,
        "settings.set",
        json!({"key": "mux.column_presets", "value": "0.4, 0.8, bad, 3"}),
    );
    assert!((w(&r) - 0.4).abs() < 1e-6);
    assert!((w(&r) - 0.8).abs() < 1e-6);
    ok(
        &r,
        "settings.set",
        json!({"key": "mux.column_presets", "value": "nonsense"}),
    );
    assert_eq!(
        code(&r, "layout.columns.cycle", json!({"tab": t})),
        "invalid_state"
    );
    // The third column is off the viewport but its process lives and is addressable.
    ok(
        &r,
        "settings.set",
        json!({"key": "mux.column_presets", "value": "1.0"}),
    );
    w(&r);
    let rc = rect_of(&r, &t, &c);
    assert!(rc[0] >= 1.0, "off to the right: {rc:?}");
    assert!(ok(&r, "session.list", json!({})).as_array().unwrap().len() >= 3);
    assert_eq!(
        ok(&r, "layout.columns.scroll", json!({"tab": t, "offset": 2}))["offset"],
        2
    );
    assert!(rect_of(&r, &t, &c)[0] < 1.0, "scrolled into view");
}

#[test]
fn borders_move_by_cells_within_minimum_sizes_and_bad_drops_change_nothing() {
    let r = rt();
    let ws = workspace(&r, "w");
    let (t, a, _) = tab(&r, &ws, "t");
    let b = split(&r, &a, "right");
    let c = split(&r, &b, "down");
    let grid = json!({"cols": 100, "rows": 40, "min_cells": 10});
    let mv = |p: &str, edge: &str, d: i64| {
        let mut args = grid.as_object().unwrap().clone();
        args.extend([
            ("pane".to_string(), json!(p)),
            ("edge".to_string(), json!(edge)),
            ("delta_cells".to_string(), json!(d)),
        ]);
        r.call("pane.resize_edge", Value::Object(args))
    };
    // Dragging a's right border 10 cells grows a from 50 to 60 columns and shrinks both b and c.
    let v = mv(&a, "right", 10).unwrap();
    assert_eq!(
        (v["moved_cells"].as_i64(), v["clamped"].as_bool()),
        (Some(10), Some(false))
    );
    assert!((rect_of(&r, &t, &a)[2] - 0.6).abs() < 1e-5);
    assert!(
        (rect_of(&r, &t, &b)[2] - 0.4).abs() < 1e-5 && (rect_of(&r, &t, &c)[2] - 0.4).abs() < 1e-5,
        "one shared divider moves both neighbours"
    );
    // The same border seen from the other side: b's left edge growing b by 5 moves it back.
    let v = mv(&b, "left", 5).unwrap();
    assert_eq!(v["moved_cells"], 5);
    assert!((rect_of(&r, &t, &a)[2] - 0.55).abs() < 1e-5);
    // Past the minimum it stops at the minimum and says so.
    let v = mv(&a, "right", 80).unwrap();
    assert_eq!(
        (v["clamped"].as_bool(), v["moved_cells"].as_i64()),
        (Some(true), Some(35))
    );
    assert!(
        (rect_of(&r, &t, &b)[2] - 0.1).abs() < 1e-5,
        "the other side keeps 10 cells"
    );
    let v = mv(&a, "right", -200).unwrap();
    assert_eq!(v["clamped"], true);
    assert!((rect_of(&r, &t, &a)[2] - 0.1).abs() < 1e-5);
    // A tab edge has no border; vertical borders work too.
    assert_eq!(mv(&a, "left", 3).unwrap_err().code, "invalid_params");
    let v = mv(&b, "down", 5).unwrap();
    assert_eq!(v["moved_cells"], 5);
    assert!(rect_of(&r, &t, &b)[3] > 0.5 && rect_of(&r, &t, &c)[3] < 0.5);
    assert_eq!(mv(&c, "up", 5).unwrap()["moved_cells"], 5);
    assert_eq!(mv(&a, "sideways", 1).unwrap_err().code, "invalid_params");
    assert_eq!(
        code(
            &r,
            "pane.resize_edge",
            json!({"pane": a, "edge": "right", "delta_cells": 1, "cols": 0, "rows": 10})
        ),
        "invalid_params"
    );
    // Dropping a pane on itself, an unknown edge, or a missing target leaves the topology alone.
    let before = ok(&r, "layout.get", json!({}))["model"].clone();
    ok(
        &r,
        "pane.retile",
        json!({"pane": a, "target": a, "edge": "left"}),
    );
    for bad in [
        json!({"pane": a, "target": b, "edge": "middle"}),
        json!({"pane": a, "target": "p404", "edge": "left"}),
    ] {
        assert!(r.call("pane.retile", bad.clone()).is_err(), "{bad}");
    }
    assert_eq!(ok(&r, "layout.get", json!({}))["model"], before);
    assert_eq!(
        ok(
            &r,
            "settings.get",
            json!({"key": "mux.drop_preview_delay_ms"})
        )["value"],
        150
    );
    ok(
        &r,
        "settings.set",
        json!({"key": "mux.drop_preview_delay_ms", "value": 400}),
    );
    assert_eq!(
        code(
            &r,
            "settings.set",
            json!({"key": "mux.drop_preview_delay_ms", "value": 99999})
        ),
        "invalid_params"
    );
}

// ---- CORE-029: capture scope and unwrapping -------------------------------------------------

#[test]
fn capture_reads_recent_and_all_history_wrapped_or_unwrapped_within_limits() {
    let r = rt();
    let long: String = (0..100)
        .map(|i| char::from(b'a' + (i % 26) as u8))
        .collect();
    let script = format!(
        "i=1; while [ $i -le 60 ]; do echo line-$i; i=$((i+1)); done; echo {long}; echo END; sleep 60"
    );
    let sid = ok(
        &r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", script], "cols": 40, "rows": 10}),
    )["session"]
        .as_str()
        .unwrap()
        .to_string();
    wait_text(&r, &sid, "END");
    let cap = |p: Value| {
        let mut a = json!({"session": sid}).as_object().unwrap().clone();
        a.extend(p.as_object().unwrap().clone());
        ok(&r, "pane.capture", Value::Object(a))
    };
    // The viewport holds only the last 10 rows; history reaches line-1.
    let vis = cap(json!({}));
    assert!(!vis["text"].as_str().unwrap().contains("line-1\n"));
    assert_eq!(vis["scope"], "visible viewport");
    let all = cap(json!({"scope": "all"}));
    let text = all["text"].as_str().unwrap();
    assert!(text.starts_with("line-1\n"), "{text:.60}");
    assert!(text.contains("line-60\n") && text.contains("END"));
    // Wrapped: the long line is cut at 40 columns; unwrapped it is one line again.
    assert!(!text.contains(&long) && text.contains(&long[..40]));
    let joined = cap(json!({"scope": "all", "unwrap": true}));
    assert!(
        joined["text"]
            .as_str()
            .unwrap()
            .contains(&format!("{long}\n")),
        "{}",
        joined["text"]
    );
    assert_eq!(joined["unwrapped"], true);
    // Recent N rows (counted on screen) are the newest, in order; unwrapping joins what is in them.
    let recent = cap(json!({"scope": "recent", "lines": 6, "unwrap": true}));
    let lines: Vec<&str> = recent["text"].as_str().unwrap().lines().collect();
    assert_eq!(lines.last(), Some(&"END"), "{:?}", recent["text"]);
    assert!(
        lines.len() <= 6 && long.ends_with(lines[lines.len() - 2]),
        "{:?}",
        recent["text"]
    );
    // Size limits keep the newest part and say so.
    let small = cap(json!({"scope": "all", "max_bytes": 64}));
    assert_eq!(small["truncated"], true);
    assert!(
        small["text"].as_str().unwrap().len() <= 64
            && small["text"].as_str().unwrap().ends_with("END\n")
    );
    // Bad requests are refused: unwrap of the viewport, rich formats for history, unknown scope.
    for bad in [
        json!({"unwrap": true}),
        json!({"scope": "all", "format": "html"}),
        json!({"scope": "everything"}),
        json!({"format": "pdf"}),
    ] {
        let mut a = json!({"session": sid}).as_object().unwrap().clone();
        a.extend(bad.as_object().unwrap().clone());
        assert_eq!(
            code(&r, "pane.capture", Value::Object(a)),
            "invalid_params",
            "{bad}"
        );
    }
    // Rich formats still work for the viewport.
    assert!(
        cap(json!({"format": "html"}))["text"]
            .as_str()
            .unwrap()
            .contains("END")
    );
}

// ---- CORE-032: hints with labels and wrapped paths ------------------------------------------

#[test]
fn hints_have_labels_spans_and_paths_that_wrap_are_one_hint() {
    let r = rt();
    let long = "/usr/share/some/deeply/nested/directory/with/a/very/long/file-name.txt";
    let script = format!(
        "echo see {long} now; echo go to https://example.test/a/b. then; echo hash deadbeef and deadbeef; echo END; sleep 60"
    );
    let sid = ok(
        &r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", script], "cols": 40, "rows": 12}),
    )["session"]
        .as_str()
        .unwrap()
        .to_string();
    wait_text(&r, &sid, "END");
    let h = ok(&r, "session.hints", json!({"session": sid}));
    let items = h["items"].as_array().unwrap();
    let path = items.iter().find(|i| i["kind"] == "path").unwrap();
    assert_eq!(path["text"], long, "exact text across the row break");
    assert_eq!(path["wrapped"], true);
    let spans = path["spans"].as_array().unwrap();
    assert!(spans.len() >= 2 && spans[0]["y"] != spans[1]["y"]);
    let covered: u64 = spans.iter().map(|s| s["len"].as_u64().unwrap()).sum();
    assert_eq!(
        covered as usize,
        long.len(),
        "the rectangles together cover exactly the path"
    );
    let url = items.iter().find(|i| i["kind"] == "url").unwrap();
    assert_eq!(
        url["text"], "https://example.test/a/b",
        "trailing punctuation is not part of it"
    );
    assert_eq!(
        items.iter().filter(|i| i["kind"] == "hash").count(),
        1,
        "duplicates are shown once"
    );
    // Labels are short, unique and no label starts another.
    let labels: Vec<&str> = items.iter().map(|i| i["label"].as_str().unwrap()).collect();
    assert_eq!(labels.len(), 3);
    for (i, a) in labels.iter().enumerate() {
        for (j, b) in labels.iter().enumerate() {
            assert!(i == j || !b.starts_with(a), "{labels:?}");
        }
    }
    // Reading order: the path comes first on screen.
    assert_eq!(items[0]["kind"], "path");
}

// ---- CORE-034: synchronized output is bounded in time ---------------------------------------

#[test]
fn synchronized_updates_are_held_only_briefly_and_malformed_ones_recover() {
    let r = rt();
    let screen = |sid: &str| {
        ok(&r, "session.read", json!({"session": sid}))["text"]
            .as_str()
            .unwrap()
            .to_string()
    };
    // A well-formed update shows once it ends, as one frame.
    let done = sh(
        &r,
        "printf '\\033[?2026h'; echo PART1; echo PART2; printf '\\033[?2026l'; sleep 60",
    );
    wait_text(&r, &done, "PART2");
    // A program that never ends its update is shown anyway after the limit.
    let started = Instant::now();
    let stuck = sh(&r, "printf '\\033[?2026h'; echo HELD-BACK; sleep 60");
    thread::sleep(Duration::from_millis(250));
    if started.elapsed() < Duration::from_millis(800) {
        assert!(
            !screen(&stuck).contains("HELD-BACK"),
            "held while the update is open"
        );
    }
    wait_text(&r, &stuck, "HELD-BACK");
    assert!(
        started.elapsed() >= Duration::from_millis(900),
        "not before the limit: {:?}",
        started.elapsed()
    );
    // Further output while it is still stuck is shown promptly (the limit has passed).
    let live = sh(
        &r,
        "printf '\\033[?2026h'; echo ONE; sleep 1.3; echo TWO; sleep 60",
    );
    wait_text(&r, &live, "TWO");
    // Malformed or stray sequences do not wedge the screen.
    let bad = sh(
        &r,
        "printf '\\033[?2026l'; printf '\\033[?2026'; printf 'x\\033[?2026;1h junk'; echo RECOVERED; sleep 60",
    );
    wait_text(&r, &bad, "RECOVERED");
}

// ---- CORE-036: buffers belong to the connection that made them ------------------------------

#[test]
fn buffers_belong_to_their_connection_and_cannot_be_forged_or_forced_by_others() {
    let r = rt();
    let sock = daemon(r.clone(), "buffers");
    let mut a = seyal_core::client::Client::connect(&sock).unwrap();
    let mut b = seyal_core::client::Client::connect(&sock).unwrap();
    a.call(
        "buffer.set",
        json!({"name": "notes", "text": "password=hunter2 and more"}),
    )
    .unwrap();
    let list = a.call("buffer.list", json!({})).unwrap();
    assert!(
        !list.to_string().contains("hunter2"),
        "listing is redacted: {list}"
    );
    // The owner is the connection, not something it claims.
    let forged = b
        .call(
            "buffer.set",
            json!({"name": "mine", "text": "x", "owner": "someone-else"}),
        )
        .unwrap_err()
        .to_string();
    assert!(forged.contains("denied"), "{forged}");
    // Another connection cannot overwrite or delete it, and force needs admin.
    let e = b
        .call("buffer.set", json!({"name": "notes", "text": "overwrite"}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("belongs to"), "{e}");
    let e = b
        .call("buffer.delete", json!({"name": "notes"}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("belongs to"), "{e}");
    // A connection narrowed to read cannot force or read content.
    b.call("core.restrict", json!({"scopes": ["read", "input"]}))
        .unwrap();
    let e = b
        .call("buffer.delete", json!({"name": "notes", "force": true}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("denied"), "{e}");
    let mut c = seyal_core::client::Client::connect(&sock).unwrap();
    c.call("core.restrict", json!({"scopes": ["read"]}))
        .unwrap();
    assert!(
        c.call("buffer.get", json!({"name": "notes"}))
            .unwrap_err()
            .to_string()
            .contains("denied"),
        "content needs input scope"
    );
    assert_eq!(
        c.call("buffer.list", json!({})).unwrap()[0]["name"],
        "notes",
        "the redacted list is readable"
    );
    // The owner can read, replace and delete its own.
    assert!(
        a.call("buffer.get", json!({"name": "notes"})).unwrap()["text"]
            .as_str()
            .unwrap()
            .contains("hunter2")
    );
    a.call("buffer.set", json!({"name": "notes", "text": "second"}))
        .unwrap();
    a.call("buffer.delete", json!({"name": "notes"})).unwrap();
    // An admin connection (the default) may force.
    a.call("buffer.set", json!({"name": "a1", "text": "1"}))
        .unwrap();
    let mut d = seyal_core::client::Client::connect(&sock).unwrap();
    d.call("buffer.delete", json!({"name": "a1", "force": true}))
        .unwrap();
}

// ---- CORE-037: selection details --------------------------------------------------------------

#[test]
fn selecting_by_word_and_line_drag_with_scrolling_and_copy_on_release() {
    let r = rt();
    let sid = ok(&r, "session.create", json!({"argv": ["/bin/sh", "-c", "i=1; while [ $i -le 30 ]; do echo row-$i alpha beta-$i; i=$((i+1)); done; echo DONE; sleep 60"], "cols": 40, "rows": 8}))["session"].as_str().unwrap().to_string();
    wait_text(&r, &sid, "DONE");
    let sel =
        |r: &Arc<Runtime>| ok(r, "session.selection", json!({"session": sid}))["text"].clone();
    let until_sel = |want: &str| until("selection", || sel(&r).as_str() == Some(want));
    // Find a row with "alpha" to click on.
    let rows = ok(&r, "session.read", json!({"session": sid}))["text"]
        .as_str()
        .unwrap()
        .to_string();
    let y = rows.lines().position(|l| l.contains("alpha")).unwrap() as u16;
    let x = rows.lines().nth(y as usize).unwrap().find("alpha").unwrap() as u16 + 1;
    ok(
        &r,
        "session.select",
        json!({"session": sid, "select": {"Start": {"x": x, "y": y, "unit": "Word"}}}),
    );
    until_sel("alpha");
    ok(
        &r,
        "session.select",
        json!({"session": sid, "select": {"Start": {"x": 0, "y": y, "unit": "Line"}}}),
    );
    until("a whole line", || {
        sel(&r)
            .as_str()
            .is_some_and(|t| t.contains("alpha") && t.starts_with("row-"))
    });
    // Drag: anchor, then extend to a lower row.
    ok(
        &r,
        "session.select",
        json!({"session": sid, "select": {"Start": {"x": 0, "y": 1, "unit": "Cell"}}}),
    );
    ok(
        &r,
        "session.select_drag",
        json!({"session": sid, "x": 5, "y": 3}),
    );
    until("drag text", || {
        sel(&r).as_str().is_some_and(|t| t.lines().count() == 3)
    });
    // Dragging past the edge scrolls the view and keeps extending: the selection grows into history.
    let before = sel(&r).as_str().unwrap().len();
    ok(
        &r,
        "session.select_drag",
        json!({"session": sid, "x": 5, "y": 0, "scroll_lines": -5}),
    );
    until("grew upward", || {
        sel(&r).as_str().is_some_and(|t| t.len() > before)
    });
    // Release copies only when asked (setting or flag); the selection stays either way.
    assert_eq!(
        ok(&r, "session.select_end", json!({"session": sid}))["copied"],
        false
    );
    assert!(events(&r, "clipboard.written").is_empty());
    ok(
        &r,
        "settings.set",
        json!({"key": "term.copy_on_release", "value": true}),
    );
    let e = ok(&r, "session.select_end", json!({"session": sid}));
    assert_eq!(e["copied"], true);
    assert!(events(&r, "clipboard.written").len() == 1);
    assert!(
        sel(&r).as_str().is_some_and(|t| !t.is_empty()),
        "selection stays"
    );
    ok(
        &r,
        "session.select",
        json!({"session": sid, "select": "Clear"}),
    );
    until("cleared", || {
        sel(&r).is_null() || sel(&r).as_str() == Some("")
    });
    assert_eq!(
        ok(&r, "session.select_end", json!({"session": sid}))["copied"],
        false,
        "nothing selected, nothing copied"
    );
    assert_eq!(
        ok(&r, "settings.get", json!({"key": "term.copy_on_release"}))["scope"],
        "client"
    );
}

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

// ---- ACT-011: the acting connection is on every audit surface --------------------------------------

#[test]
fn receipts_jobs_requests_and_events_name_the_client_and_origin_that_acted() {
    let r = rt();
    let sock = daemon(r.clone(), "audit");
    let mut a = seyal_core::client::Client::connect(&sock).unwrap();
    let mut b = seyal_core::client::Client::connect(&sock).unwrap();
    let rec = a
        .call(
            "receipt.start",
            json!({"actor": "tester", "target": "thing", "inputs": {}}),
        )
        .unwrap();
    assert_eq!(rec["started_by"]["origin"], "socket");
    let who_a = rec["started_by"]["client"].clone();
    assert!(
        who_a.is_string() && rec["started_by"].get("token").is_none(),
        "no token in audit data"
    );
    let done = b
        .call(
            "receipt.finish",
            json!({"id": rec["id"], "outcome": "succeeded", "exit": 0}),
        )
        .unwrap();
    assert_ne!(
        done["ended_by"]["client"], who_a,
        "finisher is a different connection"
    );
    let job = a
        .call("job.start", json!({"argv": ["/bin/echo", "hi"]}))
        .unwrap()["job"]
        .clone();
    let got = b.call("job.get", json!({"job": job})).unwrap();
    assert_eq!(got["started_by"]["client"], who_a);
    let q = a
        .call("request.create", json!({"kind": "approve", "title": "ok?"}))
        .unwrap()["id"]
        .clone();
    b.call("request.answer", json!({"id": q, "approve": true}))
        .unwrap();
    let w = a.call("request.wait", json!({"id": q})).unwrap();
    assert_eq!(
        (w["requester"].clone(), w["resolved_by"] != who_a),
        (who_a.clone(), true)
    );
    // An in-process call has no connection, so nothing is invented.
    assert!(
        ok(
            &r,
            "receipt.start",
            json!({"actor": "x", "target": "y", "inputs": {}})
        )["started_by"]
            .is_null()
    );
}

// ---- ACT-021/023: sidebar, text size and gesture options -------------------------------------------

#[test]
fn sidebar_rows_follow_templates_and_interface_options_are_client_scoped_and_validated() {
    let r = rt();
    let w = workspace(&r, "build box");
    tab(&r, &w, "a");
    tab(&r, &w, "b");
    ok(
        &r,
        "agent.start",
        json!({"name": "helper", "kind": "custom", "argv": SLEEP}),
    );
    say(&r, "helper", "working", 1);
    let rows = ok(&r, "sidebar.rows", json!({}));
    assert_eq!(
        (
            rows["state"].as_str(),
            rows["width"].as_i64(),
            rows["text_size"].as_i64()
        ),
        (Some("expanded"), Some(41), Some(12))
    );
    let list = rows["rows"].as_array().unwrap();
    assert!(
        list.iter()
            .any(|x| x["kind"] == "workspace" && x["text"] == "build box"),
        "{list:?}"
    );
    assert!(list.iter().any(|x| x["kind"] == "agent"
        && x["text"] == "helper  working"
        && x["indicator"]["shape"] == "dots"));
    ok(
        &r,
        "settings.set",
        json!({"key": "ui.sidebar_row", "value": "{name} ({tabs} tabs) [{kind}] \u{1b}[31m"}),
    );
    let rows = ok(&r, "sidebar.rows", json!({}));
    assert!(
        rows["rows"]
            .to_string()
            .contains("build box (2 tabs) [workspace]"),
        "{rows}"
    );
    assert!(
        !rows.to_string().contains('\u{1b}'),
        "controls never reach a client's row text"
    );
    // Options are validated, discoverable and client-scoped (each client keeps its own).
    for (k, bad) in [
        ("ui.sidebar", json!("floating")),
        ("ui.sidebar_width", json!(3)),
        ("ui.text_size", json!(99)),
    ] {
        assert_eq!(
            code(&r, "settings.set", json!({"key": k, "value": bad})),
            "invalid_params",
            "{k}"
        );
    }
    ok(
        &r,
        "settings.set",
        json!({"key": "ui.text_size", "value": 18, "client": "laptop"}),
    );
    assert_eq!(
        ok(
            &r,
            "settings.get",
            json!({"key": "ui.text_size", "client": "laptop"})
        )["scope"],
        "client"
    );
    assert_eq!(
        ok(&r, "sidebar.rows", json!({}))["text_size"],
        12,
        "another client is unaffected"
    );
    // The gesture settings were removed: nothing read them.
    for key in ["ui.swipe", "ui.pinch_zoom"] {
        assert_eq!(
            code(&r, "settings.get", json!({"key": key})),
            "not_found",
            "{key}"
        );
    }
    let options = ok(&r, "settings.list", json!({"section": "ui"}));
    let options = options.as_array().unwrap();
    assert!(options.iter().all(|option| option["section"] == "ui"));
    for key in ["ui.sidebar_mode", "ui.appearance", "ui.pane_header"] {
        assert!(options.iter().any(|option| option["key"] == key), "{key}");
    }
}
