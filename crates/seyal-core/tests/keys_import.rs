//! Bring your own keys (I10): reading a tmux or TOML file, the plan that changes nothing, applying
//! exactly that plan, and one Undo through the edit history.
mod common;

use std::{path::Path, sync::Arc};

use serde_json::{Value, json};
use seyal_core::{
    access::{self, Caller},
    runtime::Runtime,
};

fn runtime(dir: &Path) -> Arc<Runtime> {
    Runtime::with_state(Some(dir.join("layout.json")))
}

fn call(rt: &Arc<Runtime>, m: &str, p: Value) -> seyal_core::runtime::CallResult {
    access::with_caller(Some(Caller::full()), || rt.call(m, p))
}

fn ok(rt: &Arc<Runtime>, m: &str, p: Value) -> Value {
    call(rt, m, p).unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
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
    ok(&rt, "edit.undo", json!({}));
    assert!(binding(&rt, "ctrl+a %").is_none());
    assert_eq!(
        ok(&rt, "keys.list", json!({}))["prefixes"],
        json!(["ctrl+b"])
    );
    assert_eq!(
        call(&rt, "edit.undo", json!({})).unwrap_err().code,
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
        call(
            &rt,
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
    ok(&rt, "edit.undo", json!({}));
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

#[test]
fn undo_after_bind_unbind_and_preset_is_the_same_single_step() {
    let d = common::unique_dir("kimp-history");
    let rt = runtime(&d);
    ok(
        &rt,
        "keys.bind",
        json!({"chord": "ctrl+alt+8", "action": "pane.zoom"}),
    );
    assert_eq!(
        ok(&rt, "edit.history", json!({}))["undo"]["label"],
        "Undo Change Shortcut"
    );
    ok(&rt, "edit.undo", json!({}));
    assert!(binding(&rt, "ctrl+alt+8").is_none());
    ok(&rt, "edit.redo", json!({}));
    assert!(binding(&rt, "ctrl+alt+8").is_some());
    ok(&rt, "keys.preset", json!({"name": "prefix"}));
    assert!(binding(&rt, "ctrl+b c").is_some());
    ok(&rt, "edit.undo", json!({}));
    assert!(binding(&rt, "ctrl+b c").is_none());
    assert!(binding(&rt, "ctrl+alt+8").is_some());
    // A plan and a dry run record nothing.
    ok(&rt, "keys.import", json!({"text": FILE}));
    ok(
        &rt,
        "keys.preset",
        json!({"name": "prefix", "dry_run": true}),
    );
    assert_eq!(
        ok(&rt, "edit.history", json!({}))["redo"]["label"],
        "Redo Change Shortcut Style"
    );
}

#[test]
fn undo_is_refused_when_the_keys_changed_meanwhile() {
    let d = common::unique_dir("kimp-stale-undo");
    let rt = runtime(&d);
    let digest = ok(&rt, "keys.import", json!({"text": FILE}))["plan"].clone();
    ok(&rt, "keys.import", json!({"text": FILE, "plan": digest}));
    // Changed without a person's identity: no history entry, so the keys differ from the step.
    rt.call(
        "keys.bind",
        json!({"chord": "ctrl+alt+7", "action": "pane.zoom"}),
    )
    .ok();
    assert!(call(&rt, "edit.undo", json!({})).is_err());
}

fn classic_d(rt: &Arc<Runtime>) -> Value {
    binding(rt, "ctrl+b d").unwrap()["action"].clone()
}

#[test]
fn new_users_get_the_tmux_keys_and_people_with_the_old_style_keep_theirs() {
    // A new user: the usual tmux keys.
    let d = common::unique_dir("kimp-tmux-new");
    let rt = runtime(&d);
    ok(&rt, "keys.preset", json!({"name": "prefix"}));
    let want = [
        ("ctrl+b %", "pane.split"),
        ("ctrl+b \"", "pane.split"),
        ("ctrl+b d", "window.close"),
        ("ctrl+b !", "pane.break_out"),
        ("ctrl+b space", "layout.choose"),
        ("ctrl+b ?", "help.keys"),
        ("ctrl+b c", "tab.create"),
        ("ctrl+b &", "tab.close"),
    ];
    for (chord, action) in want {
        assert_eq!(
            binding(&rt, chord).expect(chord)["action"],
            action,
            "{chord}"
        );
    }
    // Applied again it stays the same.
    ok(&rt, "keys.preset", json!({"name": "prefix"}));
    assert_eq!(classic_d(&rt), "window.close");
    // Someone who has the old style (written by an earlier build): the old keys, also when the
    // style is applied again, and the new ones only on purpose.
    let old = common::unique_dir("kimp-tmux-old");
    let entry = |chord: &str, action: &str, params: Value| {
        json!({"context": "global", "chord": chord, "preset": "prefix",
            "binding": {"action": action, "params": params, "repeat": false}})
    };
    std::fs::write(
        old.join("keybindings.json"),
        json!([
            entry("ctrl+b c", "tab.create", Value::Null),
            entry("ctrl+b d", "pane.split", json!({"dir": "right"})),
            entry("ctrl+b s", "pane.split", json!({"dir": "down"})),
        ])
        .to_string(),
    )
    .unwrap();
    let rt = runtime(&old);
    assert_eq!(classic_d(&rt), "pane.split");
    ok(&rt, "keys.preset", json!({"name": "prefix"}));
    assert_eq!(classic_d(&rt), "pane.split");
    assert_eq!(binding(&rt, "ctrl+b s").unwrap()["action"], "pane.split");
    assert!(binding(&rt, "ctrl+b %").is_none(), "the old table has no %");
    ok(
        &rt,
        "keys.preset",
        json!({"name": "prefix", "refresh": true}),
    );
    assert_eq!(classic_d(&rt), "window.close");
    assert_eq!(binding(&rt, "ctrl+b %").unwrap()["action"], "pane.split");
    assert!(binding(&rt, "ctrl+b s").is_none());
    // One Undo brings the old keys back.
    ok(&rt, "edit.undo", json!({}));
    assert_eq!(classic_d(&rt), "pane.split");
}
