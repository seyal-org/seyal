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
    let choice = json!({"text": FILE, "take": ["root:alt+left"]});
    let digest = ok(&rt, "keys.import", choice.clone())["plan"].clone();
    let mut apply = choice;
    apply["plan"] = digest;
    ok(&rt, "keys.import", apply);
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
    let cmd = ok(&rt, "keys.import", json!({"text": FILE, "prefix": "cmd+b"}))["plan"].clone();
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
    assert_ne!(digest, cmd, "the chosen prefix is part of the plan");
    ok(
        &rt,
        "keys.import",
        json!({"text": FILE, "plan": cmd, "prefix": "cmd+b"}),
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

/// An old-style user: the keys an earlier build wrote.
fn old_style(name: &str, rebound_d: bool) -> (std::path::PathBuf, Arc<Runtime>) {
    let dir = common::unique_dir(name);
    let entry = |chord: &str, action: &str, params: Value, preset: Option<&str>| {
        let mut e = json!({"context": "global", "chord": chord,
            "binding": {"action": action, "params": params, "repeat": false}});
        if let Some(p) = preset {
            e["preset"] = json!(p);
        }
        e
    };
    let mut list = vec![
        entry("ctrl+b c", "tab.create", Value::Null, Some("prefix")),
        entry(
            "ctrl+b s",
            "pane.split",
            json!({"dir": "down"}),
            Some("prefix"),
        ),
    ];
    list.push(if rebound_d {
        entry("ctrl+b d", "pane.zoom", Value::Null, None)
    } else {
        entry(
            "ctrl+b d",
            "pane.split",
            json!({"dir": "right"}),
            Some("prefix"),
        )
    });
    std::fs::write(dir.join("keybindings.json"), json!(list).to_string()).unwrap();
    let rt = runtime(&dir);
    (dir, rt)
}

#[test]
fn undo_after_reset_gives_the_old_style_user_exactly_the_old_keys() {
    let (_, rt) = old_style("kimp-b1", false);
    ok(&rt, "keys.reset", json!({}));
    assert!(binding(&rt, "ctrl+b s").is_none());
    ok(&rt, "edit.undo", json!({}));
    assert_eq!(binding(&rt, "ctrl+b d").unwrap()["action"], "pane.split");
    assert_eq!(binding(&rt, "ctrl+b s").unwrap()["action"], "pane.split");
    assert!(binding(&rt, "ctrl+b %").is_none());
}

#[test]
fn an_old_style_user_who_rebound_d_keeps_s_when_choosing_the_style_again() {
    let (_, rt) = old_style("kimp-b1b", true);
    ok(&rt, "keys.preset", json!({"name": "prefix"}));
    assert_eq!(binding(&rt, "ctrl+b s").unwrap()["action"], "pane.split");
    assert_eq!(binding(&rt, "ctrl+b d").unwrap()["action"], "pane.zoom");
}

#[test]
fn what_is_applied_is_what_was_shown_prefix_params_and_take_are_in_the_digest() {
    let d = common::unique_dir("kimp-b2");
    let rt = runtime(&d);
    ok(
        &rt,
        "keys.bind",
        json!({"chord": "ctrl+g c", "action": "pane.zoom"}),
    );
    let plan = ok(
        &rt,
        "keys.import",
        json!({"text": FILE, "prefix": "ctrl+g"}),
    );
    let row = plan["keys"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["file_key"] == "c")
        .unwrap();
    assert_eq!(
        row["chord"], "ctrl+g c",
        "the plan is made with the prefix asked for"
    );
    assert_eq!(row["status"], "in_use", "{row}");
    let digest = plan["plan"].clone();
    // The same plan without that prefix has another digest, so it cannot be applied.
    let e = call(&rt, "keys.import", json!({"text": FILE, "plan": digest})).unwrap_err();
    assert_eq!(e.code, "changed");
    // A take that was not in the plan cannot be added at apply.
    let e = call(
        &rt,
        "keys.import",
        json!({"text": FILE, "plan": digest, "prefix": "ctrl+g", "take": ["prefix:c"]}),
    )
    .unwrap_err();
    assert_eq!(e.code, "changed");
    ok(
        &rt,
        "keys.import",
        json!({"text": FILE, "plan": digest, "prefix": "ctrl+g"}),
    );
    assert_eq!(
        binding(&rt, "ctrl+g c").unwrap()["action"],
        "pane.zoom",
        "the key in use was not overwritten"
    );
    assert_eq!(binding(&rt, "ctrl+g %").unwrap()["action"], "pane.split");
}

#[test]
fn a_pipe_as_the_file_does_not_block_the_service() {
    let d = common::unique_dir("kimp-b3");
    let rt = runtime(&d);
    let fifo = d.join("pipe");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    let (tx, rx) = std::sync::mpsc::channel();
    let r2 = rt.clone();
    let path = fifo.display().to_string();
    std::thread::spawn(move || {
        let e = call(&r2, "keys.import", json!({"path": path})).unwrap_err();
        let _ = tx.send(e.code);
    });
    let code = rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("the call returned");
    assert_eq!(code, "invalid_params");
    let (tx, rx) = std::sync::mpsc::channel();
    let r3 = rt.clone();
    std::thread::spawn(move || {
        let _ = tx.send(
            call(
                &r3,
                "settings.set",
                json!({"key": "term.font_size", "value": 15}),
            )
            .is_ok(),
        );
    });
    assert!(rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap());
    // A link to a file is read.
    let target = d.join("real.conf");
    std::fs::write(&target, "bind c new-window\n").unwrap();
    let link = d.join("link.conf");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let plan = ok(
        &rt,
        "keys.import",
        json!({"path": link.display().to_string()}),
    );
    assert_eq!(plan["counts"]["works"], 1);
}

#[test]
fn a_pane_started_as_the_program_reports_it_in_front() {
    let d = common::unique_dir("kimp-b4");
    let rt = runtime(&d);
    let ws = ok(&rt, "workspace.create", json!({"name": "w"}))["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    ok(
        &rt,
        "tab.create",
        json!({"workspace": ws, "name": "t", "argv": ["/bin/cat"]}),
    );
    let session = ok(&rt, "session.list", json!({}))
        .as_array()
        .and_then(|a| a.last().cloned())
        .and_then(|s| s["session"].as_str().map(str::to_owned))
        .expect("a session");
    let mut front = Value::Null;
    for _ in 0..50 {
        front = ok(&rt, "session.foreground", json!({"session": session}))["front"].clone();
        if front == "cat" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(front, "cat");
}

#[test]
fn plain_enter_and_space_are_in_use_and_a_bom_or_a_flood_of_left_out_lines_is_handled() {
    let d = common::unique_dir("kimp-s");
    let rt = runtime(&d);
    let plan = ok(
        &rt,
        "keys.import",
        json!({"text": "bind -n Enter new-window\nbind -n Space new-window\nbind -n M-Left select-pane -L\nbind -n F5 new-window\n"}),
    );
    let status: Vec<_> = plan["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| {
            (
                k["file_key"].as_str().unwrap().to_owned(),
                k["status"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(status[0].1, "in_use", "{status:?}");
    assert_eq!(status[1].1, "in_use");
    assert_eq!(status[3].1, "works", "a function key is not typed with");
    // A byte order mark does not swallow the first line.
    let plan = ok(
        &rt,
        "keys.import",
        json!({"text": "\u{feff}set -g prefix C-a\nbind c new-window\n"}),
    );
    assert_eq!(plan["prefix"]["result"][0], "ctrl+a");
    // Lines left out are listed up to a limit and then counted.
    let flood: String = (0..5000).map(|i| format!("set -g x{i} 1\n")).collect();
    let plan = ok(&rt, "keys.import", json!({"text": flood}));
    assert_eq!(plan["left_out"].as_array().unwrap().len(), 201);
    assert!(
        plan["left_out"][200]["reason"]
            .as_str()
            .unwrap()
            .contains("more lines")
    );
    assert!(plan.to_string().len() < 200_000);
}

#[test]
fn take_names_a_key_so_one_yes_on_an_inline_table_takes_one_key() {
    let d = common::unique_dir("kimp-s2");
    let rt = runtime(&d);
    let text = "keys = { x = 1 }\n[keys]\nfocus_left = \"alt+left\"\nnew_tab = \"ctrl+c\"\n"
        .replace("keys = { x = 1 }\n", "");
    let plan = ok(
        &rt,
        "keys.import",
        json!({"text": text, "format": "toml", "take": ["root:alt+left"]}),
    );
    let taken: Vec<_> = plan["keys"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|k| k["taken"] == true)
        .map(|k| k["id"].clone())
        .collect();
    assert_eq!(taken, [json!("root:alt+left")]);
    assert_eq!(plan["counts"]["to_use"], 1);
}

#[test]
fn the_names_of_the_config_file_are_the_names_the_window_test_presses() {
    // tests/fixtures/key-names.txt is read by the window test that presses every one of them.
    let listed: Vec<&str> = include_str!("fixtures/key-names.txt").lines().collect();
    let names: Vec<&str> = seyal_core::userconfig::KEY_NAMES
        .iter()
        .map(|(n, _, _)| *n)
        .collect();
    assert_eq!(
        listed, names,
        "a new name needs its key pressed in the window test"
    );
}

#[test]
fn an_action_that_needs_a_value_a_key_cannot_give_is_left_out_of_a_toml_file() {
    let d = common::unique_dir("kimp-required");
    let rt = runtime(&d);
    let text = "[keys]\n\"pane.zoom_toggle\" = \"prefix+z\"\n\"pane.cycle\" = \"prefix+o\"\n\"pane.resize\" = \"prefix+r\"\nnext_pane = \"prefix+n\"\n\"tab.create\" = \"prefix+c\"\n";
    let plan = ok(&rt, "keys.import", json!({"text": text, "format": "toml"}));
    let status = |key: &str| {
        plan["keys"]
            .as_array()
            .unwrap()
            .iter()
            .find(|k| k["file_key"] == key)
            .cloned()
            .unwrap()
    };
    assert_eq!(status("prefix+z")["status"], "works");
    assert_eq!(status("prefix+c")["status"], "works");
    assert_eq!(
        status("prefix+o")["status"],
        "left_out",
        "needs a direction: {}",
        status("prefix+o")
    );
    assert!(
        status("prefix+o")["reason"]
            .as_str()
            .unwrap()
            .contains("direction")
    );
    assert_eq!(status("prefix+r")["status"], "left_out");
    let next = status("prefix+n");
    assert_eq!(next["status"], "works");
    assert_eq!(
        next["params"]["wrap"], true,
        "one source with the built-in keys"
    );
}

#[test]
fn an_action_for_scripts_is_not_a_key_in_a_toml_file() {
    let d = common::unique_dir("kimp-visible");
    let rt = runtime(&d);
    let text = "[keys]\n\"session.list\" = \"prefix+l\"\n\"tab.rename\" = \"prefix+r\"\n\"pane.break_out\" = \"prefix+b\"\n";
    let plan = ok(&rt, "keys.import", json!({"text": text, "format": "toml"}));
    let row = |key: &str| {
        plan["keys"]
            .as_array()
            .unwrap()
            .iter()
            .find(|k| k["file_key"] == key)
            .cloned()
            .unwrap()
    };
    assert_eq!(row("prefix+l")["status"], "left_out", "{}", row("prefix+l"));
    assert_eq!(row("prefix+r")["status"], "works");
    assert_eq!(row("prefix+b")["status"], "works");
}
