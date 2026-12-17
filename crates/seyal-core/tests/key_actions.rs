//! Keys and mouse: the actions behind font zoom, tab broadcast, scrolling and the jump.
mod common;

use serde_json::json;
use seyal_core::runtime::Runtime;

fn two_panes(rt: &std::sync::Arc<Runtime>) -> (String, String, String) {
    let ws = rt.call("workspace.create", json!({"name":"keys"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let first = rt
        .call(
            "tab.create",
            json!({"workspace":ws,"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap();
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
    (first["tab"].as_str().unwrap().to_owned(), a, b)
}

fn selected(rt: &std::sync::Arc<Runtime>) -> Vec<String> {
    rt.call("layout.get", json!({})).unwrap()["model"]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["selected"] == true)
        .map(|p| p["id"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn font_zoom_changes_and_persists_the_font_size_within_bounds() {
    let rt = Runtime::new();
    let size = |r: &std::sync::Arc<Runtime>| {
        r.call("settings.get", json!({"key":"term.font_size"}))
            .unwrap()["value"]
            .as_i64()
            .unwrap()
    };
    let start = size(&rt);
    assert_eq!(
        rt.call("font.adjust", json!({"step":"in"})).unwrap()["size"],
        start + 1
    );
    assert_eq!(size(&rt), start + 1);
    rt.call("font.adjust", json!({"step":"out"})).unwrap();
    rt.call("font.adjust", json!({"step":"out"})).unwrap();
    assert_eq!(size(&rt), start - 1);
    assert_eq!(
        rt.call("font.adjust", json!({"step":"reset"})).unwrap()["size"],
        14
    );
    for _ in 0..80 {
        rt.call("font.adjust", json!({"step":"in"})).unwrap();
    }
    assert_eq!(size(&rt), 72);
    assert_eq!(
        rt.call("font.adjust", json!({"step":"in"})).unwrap()["changed"],
        false
    );
    assert!(rt.call("font.adjust", json!({"step":"huge"})).is_err());
}

#[test]
fn tab_broadcast_selects_every_pane_and_toggles_back() {
    let rt = Runtime::new();
    let (tab, a, b) = two_panes(&rt);
    assert!(selected(&rt).is_empty());
    let on = rt.call("tab.broadcast", json!({})).unwrap();
    assert_eq!(on["broadcast"], true);
    assert_eq!(on["tab"], tab);
    let mut got = selected(&rt);
    got.sort();
    let mut want = vec![a.clone(), b.clone()];
    want.sort();
    assert_eq!(got, want);
    let off = rt.call("tab.broadcast", json!({})).unwrap();
    assert_eq!(off["broadcast"], false);
    assert!(selected(&rt).is_empty());
    rt.call("tab.broadcast", json!({"on":true})).unwrap();
    assert_eq!(selected(&rt).len(), 2);
    assert!(rt.call("tab.broadcast", json!({"tab":"nope"})).is_err());
}

#[test]
fn session_scroll_validates_its_motion_and_attention_jump_reports_none() {
    let rt = Runtime::new();
    let (_, a, _) = two_panes(&rt);
    let session = rt.call("layout.get", json!({})).unwrap()["model"]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == a)
        .unwrap()["session"]
        .clone();
    for ok in [
        json!({"session":session,"lines":-3}),
        json!({"session":session,"pages":1}),
        json!({"session":session,"to":"top"}),
        json!({"session":session,"to":"bottom"}),
    ] {
        rt.call("session.scroll", ok).unwrap();
    }
    assert!(
        rt.call("session.scroll", json!({"session":session}))
            .is_err()
    );
    assert!(
        rt.call(
            "session.scroll",
            json!({"session":session,"lines":1,"to":"top"})
        )
        .is_err()
    );
    assert_eq!(
        rt.call("attention.jump", json!({})).unwrap()["jumped"],
        false
    );
}

#[test]
fn link_at_finds_urls_osc8_and_existing_files_and_refuses_other_schemes() {
    let rt = Runtime::new();
    let script = "printf 'see https://example.test/a, and /tmp ok\\n'; \
        printf '\\033]8;;https://osc.test/x\\033\\\\label\\033]8;;\\033\\\\ \\033]8;;javascript:alert(1)\\033\\\\bad\\033]8;;\\033\\\\\\n'; \
        printf 'none /no/such/path\\n'; sleep 20";
    let s = rt
        .call("session.create", json!({"argv":["/bin/sh","-c",script]}))
        .unwrap()["session"]
        .clone();
    rt.call(
        "session.wait",
        json!({"session":s,"contains":"/no/such/path","timeout_ms":10000}),
    )
    .unwrap();
    let at = |x: u16, y: u16| {
        rt.call("session.link_at", json!({"session":s,"x":x,"y":y}))
            .unwrap()
    };
    let url = at(8, 0);
    assert_eq!(url["url"], "https://example.test/a");
    assert_eq!(url["valid"], true);
    assert_eq!(url["spans"][0]["x"], 4);
    assert_eq!(url["spans"][0]["len"], 22);
    let file = at(33, 0);
    assert_eq!(file["url"], "file:///tmp");
    assert_eq!(file["kind"], "file");
    let osc = at(2, 1);
    assert_eq!(osc["url"], "https://osc.test/x");
    assert_eq!(osc["kind"], "osc8");
    assert_eq!(osc["spans"][0]["x"], 0);
    assert_eq!(osc["spans"][0]["len"], 5);
    let bad = at(7, 1);
    assert_eq!(bad["valid"], false, "{bad}");
    assert!(at(7, 2)["url"].is_null());
    assert!(at(0, 0)["url"].is_null());
}

#[test]
fn break_out_moves_a_pane_to_its_own_tab_and_keeps_the_session() {
    let rt = Runtime::new();
    let (tab, a, b) = two_panes(&rt);
    let session_of = |pane: &str| {
        rt.call("layout.get", json!({})).unwrap()["model"]["panes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == pane)
            .unwrap()["session"]
            .clone()
    };
    let before = session_of(&b);
    let out = rt
        .call("pane.break_out", json!({"pane":b, "name":"Shell"}))
        .unwrap();
    let new_tab = out["tab"].as_str().unwrap();
    assert_ne!(new_tab, tab);
    assert_eq!(session_of(&b), before);
    let layout = rt.call("layout.get", json!({})).unwrap();
    assert_eq!(layout["rects"][new_tab].as_array().unwrap().len(), 1);
    let created = layout["model"]["workspaces"][0]["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tab| tab["id"] == new_tab)
        .unwrap();
    assert_eq!(created["name"], "Shell");
    assert_eq!(created["name_is_custom"], true);
    assert_eq!(layout["rects"][tab.as_str()].as_array().unwrap().len(), 1);
    assert_eq!(layout["rects"][tab.as_str()][0]["pane"], a);
    // The new tab is the shown one, and a lone pane cannot be broken out again.
    let err = rt.call("pane.break_out", json!({"pane":b})).unwrap_err();
    assert_eq!(err.code, "invalid_params");
}

#[test]
fn foreground_names_the_program_in_front_of_the_shell() {
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name":"fg"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace":ws,"argv":["/bin/sh","-i"]}),
        )
        .unwrap();
    let session = rt.call("layout.get", json!({})).unwrap()["model"]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == tab["pane"])
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let fg = || {
        rt.call("session.foreground", json!({"session":session}))
            .unwrap()
    };
    assert_eq!(fg()["running"], false, "a shell at its prompt");
    rt.call(
        "session.type_text",
        json!({"session":session,"text":"sleep 30\n"}),
    )
    .unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while fg()["running"] != true {
        assert!(std::time::Instant::now() < end, "sleep never showed up");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(fg()["name"], "sleep");
    rt.call(
        "session.send_key",
        json!({"session":session,"key":"c","ctrl":true}),
    )
    .unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while fg()["running"] != false {
        assert!(std::time::Instant::now() < end, "sleep never ended");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

#[test]
fn running_lists_programs_idle_shells_and_the_notice_is_claimed_once() {
    let rt = Runtime::new();
    let (tab, a, _b) = two_panes(&rt);
    let all = rt.call("session.running", json!({})).unwrap();
    let items = all["items"].as_array().unwrap();
    assert_eq!(items.len(), 2, "{all}");
    assert!(
        items
            .iter()
            .all(|i| i["kind"] == "program" && i["name"] == "sleep" && i["tab"] == tab.as_str())
    );
    assert!(items.iter().any(|i| i["pane"] == a.as_str()));
    assert_eq!(all["idle_shells"], 0);
    assert_eq!(all["pending_requests"], 0);
    assert!(
        rt.call("session.running", json!({"x": 1})).is_err(),
        "unknown parameters are refused"
    );

    // A login shell with nothing in front of it is an idle shell, not an item.
    let idle = Runtime::new();
    let ws = idle
        .call("workspace.create", json!({"name":"idle"}))
        .unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    idle.call("tab.create", json!({"workspace":ws})).unwrap();
    // A pane started as an interactive shell with explicit arguments is a shell too.
    idle.call(
        "tab.create",
        json!({"workspace":ws,"argv":["/bin/sh","-i"]}),
    )
    .unwrap();
    let none = idle.call("session.running", json!({})).unwrap();
    assert_eq!(none["items"].as_array().unwrap().len(), 0, "{none}");
    assert_eq!(none["idle_shells"], 2);

    // Without a state directory the notice is never remembered.
    let n = |rt: &std::sync::Arc<Runtime>| rt.call("notice.claim", json!({"notice":"background"}));
    assert_eq!(n(&rt).unwrap()["first"], true);
    assert_eq!(n(&rt).unwrap()["first"], true);
    assert!(rt.call("notice.claim", json!({"notice":"../x"})).is_err());
}

#[test]
fn a_notice_is_claimed_once_across_restarts_of_the_same_state() {
    let dir = common::unique_dir("notice-once");
    let file = dir.join("terminal-runtime.json");
    let claim = || {
        let rt = Runtime::with_state(Some(file.clone()));
        rt.call("notice.claim", json!({"notice":"background"}))
            .unwrap()
    };
    assert_eq!(claim()["first"], true);
    assert_eq!(claim()["first"], false);
    assert!(dir.join("notices").join("background").exists());
}

#[test]
fn quit_behavior_defaults_to_ask_and_takes_only_its_choices() {
    let rt = Runtime::new();
    let get = || {
        rt.call("settings.get", json!({"key":"quit.behavior"}))
            .unwrap()["value"]
            .clone()
    };
    assert_eq!(get(), "ask");
    for choice in ["keep", "stop", "ask"] {
        rt.call(
            "settings.set",
            json!({"key":"quit.behavior","value":choice}),
        )
        .unwrap();
        assert_eq!(get(), choice);
    }
    assert!(
        rt.call(
            "settings.set",
            json!({"key":"quit.behavior","value":"always"})
        )
        .is_err()
    );
}
