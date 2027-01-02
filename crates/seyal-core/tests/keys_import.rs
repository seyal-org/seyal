//! Bring your own keys (I10): reading a tmux or TOML file, the plan that changes nothing, applying
//! exactly that plan, and one Undo.
mod common;

use std::{path::Path, sync::Arc};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn runtime(dir: &Path) -> Arc<Runtime> {
    Runtime::with_state(Some(dir.join("layout.json")))
}

fn ok(rt: &Arc<Runtime>, m: &str, p: Value) -> Value {
    rt.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

const FILE: &str = "set -g prefix C-a\nbind c new-window\nbind % split-window -h\nbind '\"' split-window -v\nbind -n M-Left select-pane -L\nbind -n C-c copy-mode\nbind r run-shell 'date'\nrun-shell ~/.tmux/plugins/tpm/tpm\nbind z resize-pane -Z\n";

fn binding(rt: &Arc<Runtime>, chord: &str) -> Option<Value> {
    ok(rt, "keys.list", json!({}))["bindings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["chord"] == chord)
        .cloned()
}

#[test]
fn the_plan_shows_each_key_and_changes_nothing() {
    let d = common::unique_dir("kimp-plan");
    let rt = runtime(&d);
    let before = ok(&rt, "keys.list", json!({}));
    let plan = ok(&rt, "keys.import", json!({"text": FILE}));
    assert_eq!(
        ok(&rt, "keys.list", json!({})),
        before,
        "a plan changes nothing"
    );
    assert_eq!(plan["applied"], false);
    assert_eq!(plan["prefix"]["result"][0], "ctrl+a");
    let c = &plan["counts"];
    assert_eq!(
        (c["keys"].as_u64(), c["works"].as_u64()),
        (Some(7), Some(4))
    );
    assert_eq!(c["in_use"], 2, "{plan}");
    assert_eq!(c["left_out"], 1);
    assert_eq!(
        plan["left_out"].as_array().unwrap().len(),
        1,
        "the run-shell line"
    );
    let keys = plan["keys"].as_array().unwrap();
    let row = |line: u64| keys.iter().find(|k| k["line"] == line).unwrap();
    assert_eq!(row(3)["chord"], "ctrl+a %");
    assert_eq!(row(3)["status"], "works");
    assert_eq!(row(5)["status"], "in_use");
    assert_eq!(row(6)["reason"], "Stops the program");
    assert_eq!(row(7)["status"], "left_out");
    assert!(
        keys.iter()
            .all(|k| !k["chord"].as_str().unwrap().contains("cmd"))
    );
}

#[test]
fn applying_writes_the_plan_and_one_undo_brings_the_keys_back() {
    let d = common::unique_dir("kimp-apply");
    let rt = runtime(&d);
    let plan = ok(&rt, "keys.import", json!({"text": FILE}));
    let digest = plan["plan"].clone();
    let out = ok(&rt, "keys.import", json!({"text": FILE, "plan": digest}));
    assert_eq!(out["applied"], true);
    assert_eq!(binding(&rt, "ctrl+a %").unwrap()["action"], "pane.split");
    assert!(
        binding(&rt, "alt+left").is_none(),
        "a key in use is not taken unasked"
    );
    assert_eq!(ok(&rt, "keys.list", json!({}))["prefixes"][0], "ctrl+a");
    assert_eq!(
        ok(&rt, "keys.list", json!({}))["prefixes"][1],
        "ctrl+b",
        "the old prefix still works"
    );
    let again = ok(&runtime(&d), "keys.list", json!({}));
    assert!(again["bindings"].to_string().contains("ctrl+a %"), "saved");
    ok(&rt, "keys.undo", json!({}));
    assert!(binding(&rt, "ctrl+a %").is_none());
    assert_eq!(
        ok(&rt, "keys.list", json!({}))["prefixes"],
        json!(["ctrl+b"])
    );
    assert_eq!(
        rt.call("keys.undo", json!({})).unwrap_err().code,
        "not_found"
    );
}

#[test]
fn a_key_in_use_is_taken_only_when_the_person_says_so() {
    let d = common::unique_dir("kimp-take");
    let rt = runtime(&d);
    let digest = ok(&rt, "keys.import", json!({"text": FILE}))["plan"].clone();
    ok(
        &rt,
        "keys.import",
        json!({"text": FILE, "plan": digest, "take": [5]}),
    );
    assert_eq!(
        binding(&rt, "alt+left").unwrap()["action"],
        "pane.focus_directional"
    );
    assert!(binding(&rt, "ctrl+c").is_none());
}

#[test]
fn a_stale_plan_is_refused_and_the_prefix_can_be_chosen() {
    let d = common::unique_dir("kimp-stale");
    let rt = runtime(&d);
    let digest = ok(&rt, "keys.import", json!({"text": FILE}))["plan"].clone();
    let other = "bind c new-window\n";
    let e = rt
        .call("keys.import", json!({"text": other, "plan": digest}))
        .unwrap_err();
    assert_eq!(e.code, "changed");
    let e = rt
        .call(
            "keys.import",
            json!({"text": FILE, "plan": digest, "prefix": "x"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "invalid_params");
    ok(
        &rt,
        "keys.import",
        json!({"text": FILE, "plan": digest, "prefix": "cmd+b"}),
    );
    assert_eq!(binding(&rt, "cmd+b %").unwrap()["action"], "pane.split");
}

#[test]
fn a_file_is_read_only_for_a_person_and_a_bad_file_gives_reasons() {
    let d = common::unique_dir("kimp-file");
    let rt = runtime(&d);
    let f = d.join("tmux.conf");
    std::fs::write(&f, "bind c new-window\n").unwrap();
    let plan = ok(&rt, "keys.import", json!({"path": f.to_string_lossy()}));
    assert_eq!(plan["counts"]["works"], 1);
    assert_eq!(plan["source"]["bytes"], 18);
    let empty = ok(&rt, "keys.import", json!({"text": ""}));
    assert_eq!(empty["counts"]["keys"], 0);
    let broken = ok(&rt, "keys.import", json!({"text": "bind c 'new-window\n"}));
    assert_eq!(broken["left_out"].as_array().unwrap().len(), 1);
    let toml = ok(
        &rt,
        "keys.import",
        json!({"text": "[keys]\nsplit_right = \"prefix+%\"\n", "format": "toml"}),
    );
    assert_eq!(toml["keys"][0]["chord"], "ctrl+b %");
    assert_eq!(
        rt.call(
            "keys.import",
            json!({"path": d.join("nope").to_string_lossy()})
        )
        .unwrap_err()
        .code,
        "not_found"
    );
}

#[test]
fn reset_all_can_be_undone() {
    let d = common::unique_dir("kimp-reset");
    let rt = runtime(&d);
    ok(
        &rt,
        "keys.bind",
        json!({"chord": "ctrl+alt+9", "action": "pane.zoom"}),
    );
    ok(&rt, "keys.reset", json!({}));
    assert!(binding(&rt, "ctrl+alt+9").is_none());
    ok(&rt, "keys.undo", json!({}));
    assert!(binding(&rt, "ctrl+alt+9").is_some());
}

#[test]
fn people_on_the_prefix_style_keep_their_keys() {
    let d = common::unique_dir("kimp-style");
    let rt = runtime(&d);
    ok(&rt, "keys.preset", json!({"name": "prefix"}));
    let old = binding(&rt, "ctrl+b d").unwrap();
    let digest = ok(&rt, "keys.import", json!({"text": FILE}))["plan"].clone();
    ok(&rt, "keys.import", json!({"text": FILE, "plan": digest}));
    assert_eq!(binding(&rt, "ctrl+b d").unwrap(), old);
}
