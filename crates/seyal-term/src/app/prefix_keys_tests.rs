//! Every key that is shown as "Works" really does what it says (I10.3, I10.7): the keys of a file
//! with every command Seyal maps, and every key of the built-in prefix style (new and old), are
//! pressed in a window with the real runtime and the effect is checked. "Works" may be said only
//! of what is in this table.

use super::prefix_gate_tests::press;
use super::*;
use crate::app::ui_tests::{serve_for_window_tests, window_on};

/// What the window and the layout look like, for telling what a key did.
struct Probe {
    tabs: Vec<String>,
    tab: String,
    focused: String,
    panes_here: usize,
    model: String,
    zoomed: bool,
    prompt: bool,
    copy_mode: bool,
    closing: bool,
    asking: bool,
    rights: usize,
    downs: usize,
}

fn leaves(node: &Value, out: &mut Vec<String>) {
    if let Some(p) = node["pane"].as_str() {
        out.push(p.to_owned());
    }
    for child in ["first", "second", "a", "b"] {
        if node[child].is_object() {
            leaves(&node[child], out);
        }
    }
    if let Some(all) = node["children"].as_array() {
        for c in all {
            leaves(c, out);
        }
    }
}

/// How many splits of this direction the tab's tree holds.
fn splits(node: &Value, dir: &str) -> usize {
    let own = usize::from(node["type"] == "split" && node["dir"] == dir);
    own + ["a", "b"]
        .iter()
        .filter(|k| node[**k].is_object())
        .map(|k| splits(&node[*k], dir))
        .sum::<usize>()
}

fn probe(app: &mut App) -> Probe {
    app.refresh_layout();
    let ws = app.last_layout["model"]["workspaces"]
        .as_array()
        .and_then(|all| all.iter().find(|w| w["id"] == app.workspace.as_str()))
        .cloned()
        .unwrap_or_default();
    let tabs: Vec<String> = ws["tabs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["id"].as_str().map(str::to_owned))
        .collect();
    let mut here = Vec::new();
    let mut here_root = None;
    if let Some(t) = ws["tabs"]
        .as_array()
        .and_then(|all| all.iter().find(|t| t["id"] == app.tab.as_str()))
    {
        leaves(&t["root"], &mut here);
        here_root = Some(t["root"].clone());
    }
    Probe {
        tabs,
        tab: app.tab.clone(),
        focused: app.focused.clone(),
        panes_here: here.len(),
        model: serde_json::to_string(&ws["tabs"]).unwrap_or_default(),
        zoomed: app.zoomed(&app.focused.clone()),
        prompt: app.overlay != Overlay::None,
        copy_mode: app.copy_mode,
        closing: app.close_window,
        asking: app.strip.is_some(),
        rights: here_root.as_ref().map_or(0, |r| splits(r, "right")),
        downs: here_root.as_ref().map_or(0, |r| splits(r, "down")),
    }
}

/// A window on a real runtime with four tabs; the second is a grid of four panes (a b / c d).
struct World {
    app: App,
    tabs: Vec<String>,
    grid: [String; 4],
}

impl Drop for World {
    /// Closes every tab, so the terminals of this world are given back before the next one.
    fn drop(&mut self) {
        self.app.refresh_layout();
        let tabs: Vec<String> = self.app.last_layout["model"]["workspaces"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|w| w["tabs"].as_array().into_iter().flatten())
            .filter_map(|t| t["id"].as_str().map(str::to_owned))
            .collect();
        for tab in tabs {
            self.app
                .call("tab.close", json!({"tab": tab, "confirm": true}));
        }
    }
}

fn pane_of(app: &mut App, tab: &str) -> String {
    app.refresh_layout();
    let mut all = Vec::new();
    for w in app.last_layout["model"]["workspaces"]
        .as_array()
        .into_iter()
        .flatten()
    {
        for t in w["tabs"].as_array().into_iter().flatten() {
            if t["id"] == tab {
                leaves(&t["root"], &mut all);
            }
        }
    }
    all.into_iter().next().unwrap_or_default()
}

fn world(old: bool) -> World {
    let sock = serve_for_window_tests(runtime(old));
    let mut app = window_on(&sock);
    crate::app::keys::prefix::remember(
        &json!({"prefixes": ["ctrl+b", "ctrl+a"], "sequence_timeout_ms": 0}),
    );
    let ws = app.workspace.clone();
    let first = app.tab.clone();
    let mut tabs = vec![first];
    for name in ["grid", "three", "four"] {
        let made = app.call(
            "tab.create",
            json!({"workspace": ws, "name": name, "argv": ["/bin/sh", "-c", "sleep 60"]}),
        );
        tabs.push(made["tab"].as_str().expect("a tab").to_owned());
    }
    let a = pane_of(&mut app, &tabs[1]);
    let split = |app: &mut App, pane: &str, dir: &str| -> String {
        let r = app.call("pane.split", json!({"pane": pane, "dir": dir}));
        r["pane"]
            .as_str()
            .unwrap_or_else(|| panic!("split: {r}"))
            .to_owned()
    };
    let b = split(&mut app, &a, "right");
    let c = split(&mut app, &a, "down");
    let d = split(&mut app, &b, "down");
    app.call("tab.activate", json!({"tab": tabs[1]}));
    app.call("pane.focus", json!({"pane": a}));
    app.refresh_layout();
    World {
        app,
        tabs,
        grid: [a, b, c, d],
    }
}

/// A runtime; with `old`, one whose saved keys are those an earlier build wrote for the prefix
/// style, so that choosing the style again gives that person the old table.
fn runtime(old: bool) -> std::sync::Arc<Runtime> {
    if !old {
        return Runtime::new();
    }
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = crate::test_support::root().join(format!(
        "oldkeys{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let entry = |chord: &str, action: &str, params: Value| {
        json!({"context": "global", "chord": chord, "preset": "prefix",
            "binding": {"action": action, "params": params, "repeat": false}})
    };
    let saved = json!([
        entry("ctrl+b d", "pane.split", json!({"dir": "right"})),
        entry("ctrl+b s", "pane.split", json!({"dir": "down"})),
    ]);
    std::fs::write(dir.join("keybindings.json"), saved.to_string()).unwrap();
    Runtime::with_state(Some(dir.join("layout.json")))
}

fn reload_keys(app: &mut App) {
    app.reload_user_bindings();
}

/// Presses the prefix and then the second step of `chord` (`ctrl+b %`), or a chord alone.
fn press_steps(app: &mut App, chord: &str) {
    for (i, step) in chord.split(' ').enumerate() {
        let mut mods = ModifiersState::empty();
        let mut key = step;
        while let Some((m, rest)) = key.split_once('+') {
            if rest.is_empty() {
                break;
            }
            match m {
                "ctrl" => mods |= ModifiersState::CONTROL,
                "alt" => mods |= ModifiersState::ALT,
                "shift" => mods |= ModifiersState::SHIFT,
                "cmd" => mods |= ModifiersState::SUPER,
                _ => break,
            }
            key = rest;
        }
        let named = match key {
            "left" => Some(NamedKey::ArrowLeft),
            "right" => Some(NamedKey::ArrowRight),
            "up" => Some(NamedKey::ArrowUp),
            "down" => Some(NamedKey::ArrowDown),
            "space" => Some(NamedKey::Space),
            "f5" => Some(NamedKey::F5),
            _ => None,
        };
        let logical = match named {
            Some(n) => WinitKey::Named(n),
            None => {
                if i > 0 && "%\"&!?$:{}<>|~^*()_+".contains(key) {
                    mods |= ModifiersState::SHIFT;
                }
                WinitKey::Character(key.into())
            }
        };
        press(app, mods, logical);
    }
}

/// The effect a key with this action must have, and how to get the window ready for it.
struct Case {
    /// Where the window starts: a closure that sets up the focus or the tab.
    setup: fn(&mut World),
    /// Whether the key did what it says.
    ok: fn(&World, &Probe, &Probe, &Value) -> bool,
}

fn idx(w: &World, i: usize) -> String {
    w.tabs[i].clone()
}

fn go(w: &mut World, i: usize) {
    let t = idx(w, i);
    w.app.call("tab.activate", json!({"tab": t}));
}

fn focus(w: &mut World, i: usize) {
    let p = w.grid[i].clone();
    w.app.call("pane.focus", json!({"pane": p}));
}

fn grid_start(w: &mut World) {
    go(w, 1);
    focus(w, 0);
}

fn case(action: &str, params: &Value) -> Option<Case> {
    let dir = params["dir"]
        .as_str()
        .or_else(|| params["direction"].as_str())
        .unwrap_or("");
    Some(match (action, dir) {
        ("tab.create", _) => Case {
            setup: grid_start,
            ok: |_, b, a, _| a.tabs.len() == b.tabs.len() + 1,
        },
        ("pane.split", _) => Case {
            setup: grid_start,
            ok: |_, b, a, p| {
                // One more pane, and the split has the direction asked for.
                a.panes_here == b.panes_here + 1
                    && if p["dir"] == "right" {
                        a.rights == b.rights + 1 && a.downs == b.downs
                    } else {
                        a.downs == b.downs + 1 && a.rights == b.rights
                    }
            },
        },
        ("pane.close" | "tab.close" | "pane.terminate", _) => Case {
            setup: grid_start,
            ok: |_, b, a, _| {
                a.prompt || a.asking || a.panes_here < b.panes_here || a.tabs.len() < b.tabs.len()
            },
        },
        ("pane.zoom" | "pane.zoom_toggle", _) => Case {
            setup: grid_start,
            ok: |_, b, a, _| a.zoomed != b.zoomed,
        },
        ("pane.focus_directional", "left") => Case {
            setup: |w| {
                go(w, 1);
                focus(w, 1)
            },
            ok: |w, _, a, _| a.focused == w.grid[0],
        },
        ("pane.focus_directional", "right") => Case {
            setup: grid_start,
            ok: |w, _, a, _| a.focused == w.grid[1],
        },
        ("pane.focus_directional", "up") => Case {
            setup: |w| {
                go(w, 1);
                focus(w, 2)
            },
            ok: |w, _, a, _| a.focused == w.grid[0],
        },
        ("pane.focus_directional", "down") => Case {
            setup: grid_start,
            ok: |w, _, a, _| a.focused == w.grid[2],
        },
        ("pane.cycle", "next") => Case {
            setup: |w| {
                go(w, 1);
                focus(w, 3)
            },
            ok: |_, b, a, _| a.focused != b.focused,
        },
        ("pane.cycle", "previous") => Case {
            setup: grid_start,
            ok: |_, b, a, _| a.focused != b.focused,
        },
        ("pane.focus_previous", _) => Case {
            setup: |w| {
                go(w, 1);
                focus(w, 0);
                focus(w, 1)
            },
            ok: |w, _, a, _| a.focused == w.grid[0],
        },
        ("tab.navigate", "next") => Case {
            setup: |w| go(w, 1),
            ok: |w, _, a, _| a.tab == w.tabs[2],
        },
        ("tab.navigate", "previous") => Case {
            setup: |w| go(w, 1),
            ok: |w, _, a, _| a.tab == w.tabs[0],
        },
        ("tab.history", _) => Case {
            setup: |w| {
                go(w, 0);
                go(w, 2)
            },
            ok: |w, _, a, _| a.tab == w.tabs[0],
        },
        ("tab.select", _) => Case {
            setup: |_| {},
            ok: |_, _, _, _| true,
        },
        ("pane.break_out", _) => Case {
            setup: grid_start,
            ok: |_, b, a, _| a.tabs.len() == b.tabs.len() + 1,
        },
        ("window.close", _) => Case {
            setup: grid_start,
            ok: |_, _, a, _| a.closing,
        },
        ("help.keys" | "layout.choose", _) => Case {
            setup: grid_start,
            ok: |_, _, a, _| a.prompt,
        },
        ("layout.template.cycle", _) => Case {
            setup: |w| {
                go(w, 0);
                let t = idx(w, 0);
                w.app
                    .call("layout.template.save", json!({"name": "one", "tab": t}));
                go(w, 1);
                let t = idx(w, 1);
                w.app
                    .call("layout.template.save", json!({"name": "grid", "tab": t}));
                // Not the layout of either template, so loading one changes it.
                let c = w.grid[2].clone();
                w.app.call("pane.split", json!({"pane": c, "dir": "down"}));
            },
            ok: |_, b, a, _| a.model != b.model,
        },
        ("copymode.enter", _) => Case {
            setup: grid_start,
            ok: |_, _, a, _| a.copy_mode,
        },
        ("tab.rename" | "workspace.rename", _) => Case {
            setup: grid_start,
            ok: |_, _, a, _| a.prompt,
        },
        ("pane.balance" | "pane.rotate_split", _) => Case {
            setup: |w| {
                grid_start(w);
                // Uneven on purpose, so that balancing changes something.
                let a = w.grid[0].clone();
                w.app.call("pane.resize", json!({"pane": a, "ratio": 0.8}));
            },
            ok: |_, b, a, _| a.model != b.model,
        },
        ("session.search", _) => Case {
            setup: grid_start,
            ok: |_, _, a, _| a.prompt,
        },
        _ => return None,
    })
}

/// Presses `chord` in a fresh world and checks the effect of `action`. `None` when it passed.
fn check(
    chord: &str,
    action: &str,
    params: &Value,
    old: bool,
    keys: &dyn Fn(&mut App),
) -> Option<String> {
    let mut w = world(old);
    keys(&mut w.app);
    reload_keys(&mut w.app);
    let Some(c) = case(action, params) else {
        return Some(format!("{chord}: {action} {params} has no verified effect"));
    };
    if action == "tab.select" {
        let target = if params["last"] == true {
            w.tabs.len() - 1
        } else {
            params["index"].as_u64().unwrap_or(99) as usize
        };
        if target >= w.tabs.len() {
            return None;
        }
        let from = if target == 0 { 1 } else { 0 };
        go(&mut w, from);
        let before = probe(&mut w.app);
        press_steps(&mut w.app, chord);
        let after = probe(&mut w.app);
        return (after.tab != w.tabs[target]).then(|| {
            format!(
                "{chord}: {action} {params} went to {} not {} ({})",
                after.tab, w.tabs[target], before.tab
            )
        });
    }
    (c.setup)(&mut w);
    let before = probe(&mut w.app);
    press_steps(&mut w.app, chord);
    std::thread::sleep(Duration::from_millis(30));
    let after = probe(&mut w.app);
    (!(c.ok)(&w, &before, &after, params)).then(|| {
        format!(
            "{chord}: {action} {params} had no effect\n{}\n{}",
            before.model, after.model
        )
    })
}

fn no_failures(failures: Vec<String>) {
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

/// Every mapped command, once, as a tmux file.
const EVERY_COMMAND: &str = "set -g prefix C-a
set -g base-index 1
bind c new-window
bind % split-window -h
bind '\"' split-window -v
bind x kill-pane
bind & kill-window
bind n next-window
bind p previous-window
bind l last-window
bind 1 select-window -t :1
bind 2 select-window -t :2
bind 3 select-window -t :3
bind 4 select-window -t :4
bind e select-window -t :$
bind f select-window -t :^
bind g select-window -t +1
bind h select-window -t -1
bind Left select-pane -L
bind Right select-pane -R
bind Up select-pane -U
bind Down select-pane -D
bind o select-pane -t :.+
bind O select-pane -t :.-
bind ';' select-pane -l
bind q last-pane
bind z resize-pane -Z
bind ! break-pane
bind '[' copy-mode
bind , rename-window
bind Space next-layout
bind y previous-layout
bind d detach-client
bind b select-layout even-horizontal
bind t select-layout tiled
bind -n F5 new-window
";

/// Imports `text`, checks what the plan says, and presses every key that is shown as working.
/// `left` are the keys the file names that must be left out.
fn every_row_of(text: &'static str, format: &'static str, left: &[&str], at_least: usize) {
    let mut failures = Vec::new();
    let sock = serve_for_window_tests(Runtime::new());
    let app = window_on(&sock);
    let plan = app.call("keys.import", json!({"text": text, "format": format}));
    let rows = plan["keys"].as_array().expect("rows").clone();
    let mut out: Vec<String> = rows
        .iter()
        .filter(|r| r["status"] != "works")
        .map(|r| r["file_key"].as_str().unwrap_or("").to_owned())
        .collect();
    out.sort();
    let mut want: Vec<String> = left.iter().map(|s| (*s).to_owned()).collect();
    want.sort();
    assert_eq!(out, want, "the keys that are left out");
    assert!(
        rows.len() >= at_least,
        "the file is read: {} keys",
        rows.len()
    );
    for r in rows.iter().filter(|r| r["status"] == "works") {
        let chord = r["chord"].as_str().unwrap().to_owned();
        let action = r["action"].as_str().unwrap().to_owned();
        let params = r["params"].clone();
        let install = |app: &mut App| {
            let plan = app.call("keys.import", json!({"text": text, "format": format}));
            let apply = json!({"text": text, "format": format, "plan": plan["plan"]});
            let _ = app.call("keys.import", apply);
        };
        if let Some(why) = check(&chord, &action, &params, false, &install) {
            failures.push(why);
        }
    }
    no_failures(failures);
}

#[test]
fn every_command_of_a_tmux_file_that_is_shown_as_works_does_what_it_says() {
    every_row_of(EVERY_COMMAND, "tmux", &[], 34);
}

/// Every short name of the config file (`tests/fixtures/key-names.txt` in Core, which Core's own
/// test keeps equal to the names it accepts) and some actions by their ids.
const EVERY_NAME: &str = include_str!("../../../seyal-core/tests/fixtures/key-names.txt");

#[test]
fn every_name_and_action_of_a_toml_file_does_what_it_says() {
    const KEYS: &str = "abcdefghijklmnopqrstuvwxyz";
    let mut text = String::from("[keys]\nprefix = \"ctrl+a\"\n");
    let mut at = 0;
    for name in EVERY_NAME.lines() {
        text += &format!("{name} = \"prefix+{}\"\n", &KEYS[at..=at]);
        at += 1;
    }
    let actions = [
        "tab.create",
        "pane.zoom_toggle",
        "pane.break_out",
        "help.keys",
        "window.close",
        "copymode.enter",
        "tab.rename",
        "layout.choose",
        "pane.focus_previous",
        "pane.rotate_split",
    ];
    let mut listed = Vec::new();
    for a in actions {
        listed.push(format!("prefix+{}", &KEYS[at..=at]));
        text += &format!("\"{a}\" = \"prefix+{}\"\n", &KEYS[at..=at]);
        at += 1;
    }
    // Actions that need a value a key cannot give are left out, not guessed.
    let needs: Vec<String> = ["pane.cycle", "tab.history", "pane.resize"]
        .iter()
        .map(|a| {
            let key = format!("prefix+{}", &KEYS[at..=at]);
            text += &format!("\"{a}\" = \"{key}\"\n");
            at += 1;
            key
        })
        .collect();
    let text: &'static str = Box::leak(text.into_boxed_str());
    let left: Vec<&str> = needs.iter().map(String::as_str).collect();
    every_row_of(text, "toml", &left, 20);
}

fn every_key_of(old: bool) {
    let mut failures = Vec::new();
    let sock = serve_for_window_tests(runtime(old));
    let app = window_on(&sock);
    app.call("keys.preset", json!({"name": "prefix"}));
    let listed = app.call("keys.list", json!({}));
    let entries: Vec<(String, String, Value)> = listed["bindings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["source"] == "preset:prefix")
        .map(|b| {
            (
                b["chord"].as_str().unwrap().to_owned(),
                b["action"].as_str().unwrap().to_owned(),
                b["params"].clone(),
            )
        })
        .collect();
    assert!(entries.len() >= 20, "{}", entries.len());
    let style = |app: &mut App| {
        app.call("keys.preset", json!({"name": "prefix"}));
    };
    for (chord, action, params) in entries {
        if let Some(why) = check(&chord, &action, &params, old, &style) {
            failures.push(why);
        }
    }
    no_failures(failures);
}

#[test]
fn every_key_of_the_new_prefix_style_does_what_it_says() {
    every_key_of(false);
}

#[test]
fn every_key_of_the_old_prefix_style_does_what_it_says() {
    every_key_of(true);
}
