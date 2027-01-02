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
fn font_zoom_starts_from_the_size_in_use_not_the_bare_setting() {
    let rt = Runtime::new();
    let resolved = |r: &std::sync::Arc<Runtime>| {
        r.call("font.resolve", json!({})).unwrap()["size"]
            .as_f64()
            .unwrap()
            .round() as i64
    };
    // Whatever size is actually in use (here the explicit setting), a zoom step moves one point
    // from THAT size — never jumping to the bare default. This is the regression: `font.adjust`
    // reads `font.resolve`, which follows term.font_size, else the terminal config, else 14.
    rt.call("settings.set", json!({"key":"term.font_size","value":20}))
        .unwrap();
    assert_eq!(resolved(&rt), 20);
    assert_eq!(
        rt.call("font.adjust", json!({"step":"in"})).unwrap()["size"],
        21
    );
    assert_eq!(resolved(&rt), 21);
    // Clearing the explicit setting falls back through resolve to the default, never a panic.
    rt.call("settings.reset", json!({"key":"term.font_size"}))
        .unwrap();
    assert_eq!(
        rt.call("font.adjust", json!({"step":"in"})).unwrap()["size"],
        resolved(&rt)
    );
}

#[test]
fn tab_broadcast_selects_every_pane_and_toggles_back() {
    let rt = Runtime::new();
    let (tab, a, b) = two_panes(&rt);
    assert!(selected(&rt).is_empty());
    for _ in 0..2 {
        let question = rt.call("tab.broadcast", json!({})).unwrap();
        assert_eq!(question["needs_confirm"], true);
        assert_eq!(question["first_use"], true);
        assert_eq!(question["params"]["tab"], tab);
        assert_eq!(question["params"]["on"], true);
        assert!(selected(&rt).is_empty());
    }
    let on = rt
        .call("tab.broadcast", json!({"tab":tab,"on":true,"confirm":true}))
        .unwrap();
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
fn p08b_broadcast_consent_only_a_person_can_remember() {
    use seyal_core::access::{Caller, with_caller};
    let dir = common::unique_dir("broadcast-consent");
    let state = dir.join("terminal-runtime.json");
    let rt = Runtime::with_state(Some(state.clone()));
    let (tab, _, _) = two_panes(&rt);
    let off = rt
        .call("tab.broadcast", json!({"tab":tab,"on":false}))
        .unwrap();
    assert_eq!(off["broadcast"], false);

    let mut restricted = Caller::full();
    restricted.approved_for = Some("agent".into());
    let answer = json!({"tab":tab,"on":true,"confirm":true});
    assert!(
        with_caller(Some(restricted), || rt
            .call("tab.broadcast", answer.clone()))
        .is_err()
    );
    assert!(selected(&rt).is_empty());
    let question = rt
        .call("tab.broadcast", json!({"tab":tab,"on":true}))
        .unwrap();
    assert_eq!(question["first_use"], true);
    assert_eq!(rt.call("tab.broadcast", answer).unwrap()["broadcast"], true);
    drop(rt);

    let rt = Runtime::with_state(Some(state));
    let (tab, _, _) = two_panes(&rt);
    let on = rt
        .call("tab.broadcast", json!({"tab":tab,"on":true}))
        .unwrap();
    assert_eq!(on["broadcast"], true);
}

#[test]
fn p08b_broadcast_reasks_when_the_reviewed_panes_change() {
    let rt = Runtime::new();
    let (tab, pane, _) = two_panes(&rt);
    let question = rt
        .call("tab.broadcast", json!({"tab":tab,"on":true}))
        .unwrap();
    rt.call(
        "pane.split",
        json!({"pane":pane,"dir":"down","argv":["/bin/sh","-c","sleep 30"]}),
    )
    .unwrap();
    let mut params = question["params"].clone();
    params["confirm"] = json!(true);
    let changed = rt.call("tab.broadcast", params).unwrap();
    assert_eq!(changed["needs_confirm"], true);
    assert_eq!(changed["selection_changed"], true);
    assert!(selected(&rt).is_empty());
    let mut params = changed["params"].clone();
    params["confirm"] = json!(true);
    assert_eq!(rt.call("tab.broadcast", params).unwrap()["broadcast"], true);
    assert_eq!(selected(&rt).len(), 3);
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
fn attention_jump_reaches_a_pane_with_a_pending_request_and_no_blocked_agent() {
    let rt = Runtime::new();
    let (_, a, b) = two_panes(&rt);
    // The request remembers the pane that had focus when it was asked: b.
    rt.call("pane.focus", json!({"pane": b})).unwrap();
    let id = rt
        .call(
            "request.create",
            json!({"kind": "approve", "title": "Run it?"}),
        )
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    rt.call("pane.focus", json!({"pane": a})).unwrap();
    let jumped = rt.call("attention.jump", json!({})).unwrap();
    assert_eq!(
        (jumped["jumped"].clone(), jumped["pane"].clone()),
        (json!(true), json!(b))
    );
    // A pane in another workspace is shown, not only focused.
    let ws = rt.call("workspace.create", json!({"name":"far"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let other = rt
        .call(
            "tab.create",
            json!({"workspace":ws,"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap();
    let c = other["pane"].as_str().unwrap().to_owned();
    rt.call("pane.focus", json!({"pane": c})).unwrap();
    let jumped = rt.call("attention.jump", json!({})).unwrap();
    assert_eq!(jumped["pane"], json!(b));
    let tabs = rt.call("tab.list", json!({})).unwrap();
    let active = tabs
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["active"] == true)
        .unwrap();
    assert_eq!(active["focus"], json!(b), "{tabs}");
    // Once answered nothing waits again.
    rt.call("request.cancel", json!({"id": id})).unwrap();
    rt.call("pane.focus", json!({"pane": a})).unwrap();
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

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn chat_links_find_markdown_targets_and_resolve_relative_files_from_the_process() {
    let rt = Runtime::new();
    let dir = std::env::temp_dir().join("chat-link-fixture");
    let actual = dir.join("actual");
    let reported = dir.join("reported");
    for path in [&actual, &reported] {
        std::fs::create_dir_all(path).unwrap();
        std::fs::write(path.join("sample.txt"), "synthetic").unwrap();
    }
    std::fs::write(actual.join("frame(1).svg"), "synthetic").unwrap();
    std::fs::create_dir(actual.join("src")).unwrap();
    std::fs::write(actual.join("src/lib.rs"), "synthetic").unwrap();
    std::fs::write(actual.join("src/Makefile"), "synthetic").unwrap();
    let actual = actual.canonicalize().unwrap();
    let sample = actual.join("sample.txt");
    let script = r#"
        cd "$1" || exit 1
        printf '\033]7;file://localhost%s\007' "$2"
        printf '[Absolute file](%s)\n' "$3"
        printf '[File URL](file://%s)\n' "$3"
        printf '[Relative file](./sample.txt)\n'
        printf '[Bare relative](sample.txt)\n'
        printf '[Balanced target](frame(1).svg)\n'
        printf '[Plain web](http://example.test) and [Secure web](https://example.test)\n'
        printf './sample.txt ../actual/sample.txt\n'
        printf '[Missing file](./absent.txt)\n'
        printf '[Unsafe target](mailto:person@example.test)\n'
        printf 'src/lib.rs:42 src/lib.rs:42:7 src/lib.rs#L42 src/missing.rs:42\n'
        printf '[Source](src/lib.rs:42) [Sample](sample.txt:42:7)\n'
        printf '[Build instructions](src/Makefile:12)\n'
        printf 'chat fixture rendered\n'
        sleep 20
    "#;
    let s = rt
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c",script,"fixture",actual,reported,sample], "cols":120}),
        )
        .unwrap()["session"]
        .clone();
    rt.call(
        "session.wait",
        json!({"session":s,"contains":"chat fixture rendered","timeout_ms":10000}),
    )
    .unwrap();
    let at = |x, y| {
        rt.call("session.link_at", json!({"session":s,"x":x,"y":y}))
            .unwrap()
    };
    let file_url = format!("file://{}", sample.display());
    for y in 0..4 {
        let link = at(2, y);
        assert_eq!(link["kind"], "markdown", "{link}");
        assert_eq!(link["url"], file_url, "{link}");
        assert_eq!(link["valid"], true, "{link}");
    }
    assert_eq!(
        at(2, 4)["url"],
        format!("file://{}/frame%281%29.svg", actual.display())
    );
    assert_eq!(at(2, 5)["url"], "http://example.test");
    assert_eq!(at(40, 5)["url"], "https://example.test");
    assert_eq!(
        at(0, 6)["url"],
        file_url,
        "the leading dot remains clickable"
    );
    assert_eq!(
        at(13, 6)["url"],
        format!("file://{}/../actual/sample.txt", actual.display())
    );
    let missing = at(2, 7);
    assert_eq!(missing["valid"], false, "{missing}");
    assert_eq!(missing["scheme"], "file", "{missing}");
    assert_eq!(missing["reason"], "the file does not exist", "{missing}");
    let unsafe_target = at(2, 8);
    assert_eq!(unsafe_target["valid"], false, "{unsafe_target}");
    assert!(
        unsafe_target["reason"]
            .as_str()
            .unwrap()
            .contains("not allowed"),
        "{unsafe_target}"
    );
    assert!(unsafe_target["scheme"].is_null(), "{unsafe_target}");
    let source_url = format!("file://{}/src/lib.rs", actual.display());
    for x in [2, 16, 31] {
        assert_eq!(at(x, 9)["url"], source_url);
    }
    assert!(at(46, 9)["url"].is_null());
    assert_eq!(at(2, 10)["kind"], "markdown");
    assert_eq!(at(2, 10)["url"], source_url);
    assert_eq!(at(26, 10)["url"], file_url);
    let build = at(2, 11);
    assert_eq!(build["kind"], "markdown");
    assert_eq!(
        build["url"],
        format!("file://{}/src/Makefile", actual.display())
    );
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
    // Each shell becomes `sleep` a moment after it starts.
    wait_until("both shells never became sleep", || {
        rt.call("session.running", json!({})).unwrap()["items"]
            .as_array()
            .is_some_and(|i| i.len() == 2 && i.iter().all(|x| x["name"] == "sleep"))
    });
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
    // A shell's own start-up scripts may still be running for a moment.
    wait_until("the shells never settled at their prompts", || {
        let v = idle.call("session.running", json!({})).unwrap();
        v["items"].as_array().is_some_and(Vec::is_empty) && v["idle_shells"] == 2
    });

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
fn a_notice_that_waits_is_kept_and_an_explicit_answer_ends_it() {
    let dir = common::unique_dir("notice-later");
    let file = dir.join("terminal-runtime.json");
    let rt = Runtime::with_state(Some(file.clone()));
    let ask = json!({"notice":"agent-reports","later_days":3});
    assert_eq!(rt.call("notice.claim", ask.clone()).unwrap()["first"], true);
    // A second window, or a restart, is not asked while the days run.
    let again = Runtime::with_state(Some(file));
    assert_eq!(
        again.call("notice.claim", ask.clone()).unwrap()["first"],
        false
    );
    assert_eq!(
        again
            .call(
                "notice.claim",
                json!({"notice":"agent-reports","settle":true})
            )
            .unwrap()["first"],
        false
    );
    assert_eq!(again.call("notice.claim", ask).unwrap()["first"], false);
    assert!(
        again
            .call("notice.claim", json!({"notice":"x","later_days":"soon"}))
            .is_err()
    );
}

#[test]
fn only_the_initial_workspace_can_suppress_a_persistent_notice() {
    let dir = common::unique_dir("initial-workspace-notice");
    let rt = Runtime::with_state(Some(dir.join("layout.json")));
    let create = |notice| {
        rt.call(
            "workspace.create",
            json!({"name":"Main","suppress_initial_notice":notice}),
        )
    };
    for notice in ["../x", "service-interruption"] {
        assert_eq!(create(notice).unwrap_err().code, "invalid_params");
    }
    assert_eq!(
        rt.call("layout.get", json!({})).unwrap()["model"]["workspaces"],
        json!([])
    );
    let workspace = rt
        .call("workspace.create", json!({"name":"Existing"}))
        .unwrap()["workspace"]
        .clone();
    let second = create("keyboard-update").unwrap()["workspace"].clone();
    assert_eq!(
        rt.call("notice.claim", json!({"notice":"keyboard-update"}))
            .unwrap()["first"],
        true
    );
    for workspace in [workspace, second] {
        rt.call(
            "workspace.close",
            json!({"workspace":workspace,"confirm":true}),
        )
        .unwrap();
    }
    create("another-update").unwrap();
    assert_eq!(
        rt.call("notice.claim", json!({"notice":"another-update"}))
            .unwrap()["first"],
        true
    );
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

fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while !ready() {
        assert!(std::time::Instant::now() < end, "{what}");
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
}

fn new_tab(rt: &std::sync::Arc<Runtime>, argv: serde_json::Value) -> (String, String) {
    let ws = rt.call("workspace.create", json!({"name":"w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let tab = rt
        .call("tab.create", json!({"workspace":ws,"argv":argv}))
        .unwrap();
    (
        tab["pane"].as_str().unwrap().to_owned(),
        tab["session"].as_str().unwrap().to_owned(),
    )
}

#[test]
fn a_pane_started_with_its_own_command_is_running_even_when_that_command_is_a_shell() {
    for argv in [
        json!(["sleep", "30"]),
        json!(["/bin/sh", "-c", "sleep 1; sleep 30"]),
        json!(["/bin/sh", "-c", "true; sleep 30; true"]),
    ] {
        let rt = Runtime::new();
        let (pane, _) = new_tab(&rt, argv.clone());
        wait_until("the pane never showed as running", || {
            rt.call("session.running", json!({"pane": pane})).unwrap()["items"]
                .as_array()
                .is_some_and(|i| i.len() == 1)
        });
        let one = rt.call("session.running", json!({"pane": pane})).unwrap();
        assert_eq!(one["idle_shells"], 0, "{argv}: {one}");
        assert_eq!(one["items"][0]["kind"], "program", "{argv}");
        assert_eq!(one["items"][0]["pane"], pane.as_str());
    }
    let rt = Runtime::new();
    assert_eq!(
        rt.call("session.running", json!({"pane": "nope"}))
            .unwrap_err()
            .code,
        "not_found"
    );
}

#[test]
fn work_left_running_behind_the_prompt_counts_and_an_exited_pane_is_not_an_idle_shell() {
    let rt = Runtime::new();
    let (pane, session) = new_tab(&rt, json!(["/bin/sh", "-i"]));
    let one = || rt.call("session.running", json!({"pane": pane})).unwrap();
    wait_until("the shell never became idle", || one()["idle_shells"] == 1);
    rt.call(
        "session.type_text",
        json!({"session":session,"text":"sleep 30 &\n"}),
    )
    .unwrap();
    wait_until("a background job was not seen", || {
        one()["items"].as_array().is_some_and(|i| i.len() == 1)
    });
    assert_eq!(one()["idle_shells"], 0);
    assert_eq!(one()["items"][0]["name"], "sleep");

    let gone = Runtime::new();
    let (pane, _) = new_tab(&gone, json!(["/bin/sh", "-c", "exit 0"]));
    wait_until("the pane never exited", || {
        let v = gone.call("session.running", json!({"pane": pane})).unwrap();
        v["items"].as_array().is_some_and(Vec::is_empty) && v["idle_shells"] == 0
    });
}

#[test]
fn activity_ignore_defaults_to_language_servers_and_a_set_value_replaces_it() {
    let rt = Runtime::new();
    let default = rt
        .call("settings.get", json!({"key":"activity.ignore"}))
        .unwrap();
    let list = default["value"].as_str().unwrap_or_default();
    for name in ["rust-analyzer", "gopls", "clangd", "lua-language-server"] {
        assert!(list.split(',').any(|n| n == name), "{name} in {list}");
    }
    for shell in [
        "sh",
        "bash",
        "zsh",
        "node",
        "pyright-langserver",
        "typescript-language-server",
    ] {
        assert!(
            !list.split(',').any(|n| n == shell),
            "{shell} must stay visible"
        );
    }
    rt.call(
        "settings.set",
        json!({"key":"activity.ignore","value":"sleep"}),
    )
    .unwrap();
    let set = rt
        .call("settings.get", json!({"key":"activity.ignore"}))
        .unwrap();
    assert_eq!(set["value"], "sleep");
}

#[test]
fn activity_ignore_filters_session_running_by_default_but_confirmations_can_include_it() {
    let rt = Runtime::new();
    let (pane, session) = new_tab(&rt, json!(["/bin/sh", "-i"]));
    wait_until("the shell never became idle", || {
        rt.call("session.running", json!({"pane": pane})).unwrap()["idle_shells"] == 1
    });
    rt.call(
        "settings.set",
        json!({"key":"activity.ignore","value":"sleep"}),
    )
    .unwrap();
    rt.call(
        "session.type_text",
        json!({"session":session,"text":"sleep 30 &\n"}),
    )
    .unwrap();
    wait_until("the ignored background process did not start", || {
        rt.call(
            "session.running",
            json!({"pane":pane,"include_ignored":true}),
        )
        .unwrap()["items"]
            .as_array()
            .is_some_and(|items| items.len() == 1)
    });

    let visible = rt.call("session.running", json!({"pane":pane})).unwrap();
    assert!(visible["items"].as_array().is_some_and(Vec::is_empty));
    let activity = rt.call("activity.state", json!({})).unwrap();
    assert!(
        activity["background"]
            .as_array()
            .is_some_and(|items| items.iter().all(|item| item["name"] != "sleep")),
        "activity must keep filtering the ignored process: {activity}"
    );
    let for_confirmation = rt
        .call(
            "session.running",
            json!({"pane":pane,"include_ignored":true}),
        )
        .unwrap();
    assert_eq!(for_confirmation["items"][0]["name"], "sleep");
    let schema = rt
        .call("api.schema", json!({"action":"session.running"}))
        .unwrap();
    let field = schema["methods"][0]["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|field| field["name"] == "include_ignored")
        .expect("confirmation query is in the typed action schema");
    assert_eq!(field["type"], "boolean");
    assert_eq!(field["required"], false);
}

#[test]
fn stopping_the_service_denies_every_waiting_request() {
    let rt = Runtime::new();
    rt.set_shutdown_hook(|| {});
    let id = rt
        .call(
            "request.create",
            json!({"kind":"approve","title":"Run the tests?","agent":"alpha"}),
        )
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        rt.call("attention.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        rt.call("session.running", json!({})).unwrap()["pending_requests"],
        1
    );
    let stop = rt.call("core.stop", json!({})).unwrap();
    assert_eq!(stop["requests_withdrawn"], 1);
    assert_eq!(
        rt.call("session.running", json!({})).unwrap()["pending_requests"],
        0
    );
    assert!(
        rt.call("attention.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty()
    );
    // The agent waiting on it hears a denial, not silence.
    let answer = rt
        .call("request.wait", json!({"id":id,"timeout_ms":1000}))
        .unwrap();
    assert_eq!(answer["status"], "cancelled", "{answer}");
}

#[test]
fn one_time_notices_are_bounded() {
    let dir = common::unique_dir("notice-cap");
    let rt = Runtime::with_state(Some(dir.join("terminal-runtime.json")));
    for i in 0..32 {
        assert_eq!(
            rt.call("notice.claim", json!({"notice": format!("n{i}")}))
                .unwrap()["first"],
            true
        );
    }
    assert_eq!(
        rt.call("notice.claim", json!({"notice":"one-more"}))
            .unwrap_err()
            .code,
        "limit"
    );
    // One already kept is still answered.
    assert_eq!(
        rt.call("notice.claim", json!({"notice":"n3"})).unwrap()["first"],
        false
    );
}
