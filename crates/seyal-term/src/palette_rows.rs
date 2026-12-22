//! The palette's rows: what `actions.search` returns, turned into display rows with key caps,
//! plus the few entries only this window can run (tabs, agents, appearance presets). Pure data in,
//! pure data out, so the arrangement is tested without a window. Titles, descriptions, groups,
//! visibility and availability all come from Core; nothing here names an action.

use serde_json::{Value, json};

use super::keys::{self, Key, Mods};

/// Rows kept per search; Core caps a reply at 100.
pub(super) const SEARCH_LIMIT: usize = 100;
/// Rows under "Popular" in the empty state.
const POPULAR_ROWS: usize = 4;
/// Rows under "Recent".
pub(super) const RECENT_ROWS: usize = 3;
/// Remembered runs.
pub(super) const RECENT_KEEP: usize = 8;

/// Key-cap labels for a chord Core reports (`ctrl+shift+t`, `ctrl+b c`).
pub(super) fn chord_labels(chord: &str, mac: bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (i, step) in chord.split(' ').filter(|s| !s.is_empty()).enumerate() {
        if i > 0 {
            out.push("then".into());
        }
        let parts: Vec<&str> = step.split('+').collect();
        let (key, mods) = parts.split_last().unwrap_or((&"", &[]));
        let has = |names: &[&str]| mods.iter().any(|m| names.contains(m));
        let mods = Mods {
            ctrl: has(&["ctrl", "control"]),
            alt: has(&["alt", "opt", "option"]),
            shift: has(&["shift"]),
            logo: has(&["cmd", "super", "meta", "logo"]),
        };
        let key = match *key {
            "enter" | "return" => Key::Char('\u{21b5}'),
            "up" => Key::Up,
            "down" => Key::Down,
            "pageup" => Key::PageUp,
            "pagedown" => Key::PageDown,
            "home" => Key::Home,
            "end" => Key::End,
            k if k.chars().count() == 1 => Key::Char(k.chars().next().unwrap_or(' ')),
            other => {
                let mut labels = keys::chord_labels(mac, mods, Key::Char(' '));
                labels.pop();
                labels.push(titled(other));
                out.extend(labels);
                continue;
            }
        };
        out.extend(keys::chord_labels(mac, mods, key));
    }
    out
}

fn titled(word: &str) -> String {
    let mut c = word.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// The chord string Core and the user's `[keys]` use for a default key (`cmd+shift+d`).
pub(super) fn chord_string(mods: Mods, key: Key) -> String {
    let mut parts: Vec<String> = Vec::new();
    for (on, name) in [
        (mods.ctrl, "ctrl"),
        (mods.alt, "alt"),
        (mods.shift, "shift"),
        (mods.logo, "cmd"),
    ] {
        if on {
            parts.push(name.into());
        }
    }
    parts.push(match key {
        Key::Char(c) => c.to_lowercase().collect(),
        Key::Up => "up".into(),
        Key::Down => "down".into(),
        Key::PageUp => "pageup".into(),
        Key::PageDown => "pagedown".into(),
        Key::Home => "home".into(),
        Key::End => "end".into(),
        _ => "f11".into(),
    });
    parts.join("+")
}

/// The key caps shown for a row, from the live table only. A key the person bound wins; then the
/// window's own default for the action, unless the person has given that key to something else
/// (`claimed` says so for a chord string); then the first plain binding Core knows. `variant` is
/// the `dir` a split row decides.
pub(super) fn chips(
    result: &Value,
    mac: bool,
    claimed: &dyn Fn(&str) -> bool,
    variant: Option<&str>,
) -> Vec<String> {
    let id = result["id"].as_str().unwrap_or("");
    let all = result["shortcuts"].as_array().cloned().unwrap_or_default();
    let chord_of = |wanted: &dyn Fn(&Value) -> bool| {
        all.iter()
            .find(|s| {
                let fits = match variant {
                    Some(dir) => s["params"]["dir"] == dir,
                    None => s["params"].is_null(),
                };
                fits && wanted(s)
            })
            .and_then(|s| s["chord"].as_str())
            .map(|c| chord_labels(c, mac))
    };
    chord_of(&|s| s["source"] != "default")
        .or_else(|| {
            keys::default_chord(mac, id, variant)
                .filter(|(mods, key)| !claimed(&chord_string(*mods, *key)))
                .map(|(mods, key)| keys::chord_labels(mac, mods, key))
        })
        .or_else(|| chord_of(&|_| true))
        .unwrap_or_default()
}

/// The tile glyph (a name from the process glyph set) of each catalogue group; a group not listed
/// keeps the action tile.
const GROUP_GLYPHS: &[(&str, &str)] = &[
    ("Settings", "build"),
    ("Appearance", "editor"),
    ("Tabs", "logs"),
    ("Panes", "container"),
    ("Layout", "container"),
    ("Workspaces", "folder"),
    ("Files", "folder"),
    ("Agents", "agent"),
    ("Terminal", "remote"),
    ("Connections", "cloud"),
    ("Data and Privacy", "db"),
    ("Navigation", "run"),
];

/// The glyph a row of `group` leads with.
fn group_glyph(group: &str) -> &'static str {
    GROUP_GLYPHS
        .iter()
        .find(|(g, _)| *g == group)
        .map_or("command", |(_, glyph)| glyph)
}

/// The display rows of one Core `actions.search` result: the row itself, then one more for each
/// variant the catalogue defines (a second way to run it with some values decided).
pub(super) fn rows_from_search(
    result: &Value,
    mac: bool,
    claimed: &dyn Fn(&str) -> bool,
) -> Vec<Value> {
    let shown = &result["presentation"];
    let text = |key: &str, fallback: &str| {
        shown[key]
            .as_str()
            .or(result[fallback].as_str())
            .unwrap_or("")
            .to_owned()
    };
    let main_preset = shown["preset"].clone();
    let dir_of = |preset: &Value| preset["dir"].as_str().map(str::to_owned);
    let mut row = json!({
        "name": result["id"],
        "title": text("title", "title"),
        "description": text("description", "description"),
        "group": text("group", "category"),
        "icon": group_glyph(&text("group", "category")),
        "advanced": shown["visibility"] == "advanced",
        "popular": shown["popular"] == true,
        "available": result["available"] != false,
        "reason": result["unavailable_reason"],
        "code": result["unavailable_code"],
        "chips": chips(result, mac, claimed, dir_of(&main_preset).as_deref()),
        "form": shown["form"],
        "fields": shown["fields"],
        "require": shown["require"],
        "submit": shown["submit"],
        "labels": shown["labels"],
        "hints": shown["hints"],
        "preset": main_preset,
        "scope": result["scope"],
    });
    if !result["args"].is_null() {
        row["args"] = result["args"].clone();
    }
    let mut out = vec![row.clone()];
    for variant in shown["variants"].as_array().into_iter().flatten() {
        let mut v = row.clone();
        let title = variant["title"].as_str().unwrap_or("");
        v["key"] = json!(format!("{}#{title}", result["id"].as_str().unwrap_or("")));
        v["title"] = json!(title);
        v["description"] = variant["description"].clone();
        v["preset"] = variant["preset"].clone();
        v["popular"] = json!(false);
        v["chips"] = json!(chips(
            result,
            mac,
            claimed,
            dir_of(&variant["preset"]).as_deref()
        ));
        out.push(v);
    }
    out
}

/// What identifies a row: its own key when it shares an action with another row.
pub(super) fn key_of(row: &Value) -> &str {
    row["key"].as_str().or(row["name"].as_str()).unwrap_or("")
}

/// A row only this window can run: `run` is the Core action and its parameters.
pub(super) fn local_row(title: &str, description: &str, group: &str, run: Value) -> Value {
    json!({
        "name": title,
        "title": title,
        "description": description,
        "group": group,
        "icon": group_glyph(group),
        "advanced": false,
        "available": true,
        "chips": [],
        "params": "{}",
        "run": run,
    })
}

/// The note under a row whose own shortcut stops working somewhere: Core's `keys.conflicts`
/// lists each chord a narrower context rebinds over the global one, and `id` is the action that
/// loses it there. None when nothing shadows it.
pub(super) fn shadow_note(conflicts: &[Value], id: &str) -> Option<String> {
    let c = conflicts.iter().find(|c| c["shadows_global"] == id)?;
    let context = c["context"].as_str().unwrap_or("another context");
    Some(format!("Its shortcut does something else in {context}."))
}

/// The entry that opens the settings window.
pub(super) fn settings_row() -> Value {
    local_row(
        "Settings\u{2026}",
        "Open the settings window.",
        "Settings",
        Value::Null,
    )
}

/// The help entry that opens the shortcut list; its keywords are the plain words for it.
pub(super) fn shortcuts_row() -> Value {
    let mut row = local_row(
        "Keyboard Shortcuts\u{2026}",
        "See every shortcut, and which ones clash. Type here to find any command.",
        "Help",
        Value::Null,
    );
    row["keywords"] = json!("keys keybindings hotkeys shortcuts help palette conflicts");
    row
}

fn same(a: &Value, b: &Value) -> bool {
    key_of(a) == key_of(b)
}

/// Orders rows for display and sets each row's `section`: Recent first (only with no query),
/// then groups in the order Core ranked them, primary rows before advanced ones. With no query
/// and no history the list is the popular starting points instead (`empty_state` is true).
pub(super) fn arrange(
    mut rows: Vec<Value>,
    query: &str,
    recents: &[String],
    show_advanced: bool,
) -> (Vec<Value>, bool) {
    if !show_advanced {
        rows.retain(|r| r["advanced"] != true);
    }
    let browsing = query.trim().is_empty();
    let mut out: Vec<Value> = Vec::new();
    let mut empty_state = false;
    if browsing {
        let recent: Vec<Value> = recents
            .iter()
            .filter_map(|name| rows.iter().find(|r| key_of(r) == name.as_str()))
            .take(RECENT_ROWS)
            .cloned()
            .collect();
        if recent.is_empty() && !show_advanced {
            let popular: Vec<Value> = rows
                .iter()
                .filter(|r| r["popular"] == true && r["advanced"] != true)
                .take(POPULAR_ROWS)
                .cloned()
                .collect();
            if !popular.is_empty() {
                empty_state = true;
                rows = popular;
                for r in &mut rows {
                    r["section"] = json!("Popular");
                }
                return (rows, empty_state);
            }
        }
        for mut r in recent {
            r["section"] = json!("Recent");
            out.push(r);
        }
    }
    let mut sections: Vec<String> = Vec::new();
    for advanced in [false, true] {
        for r in rows.iter().filter(|r| (r["advanced"] == true) == advanced) {
            let section = if advanced {
                "Advanced".to_owned()
            } else {
                r["group"].as_str().unwrap_or("Other").to_owned()
            };
            if !sections.contains(&section) {
                sections.push(section);
            }
        }
    }
    for section in sections {
        for r in &rows {
            let advanced = r["advanced"] == true;
            let own = if advanced {
                "Advanced"
            } else {
                r["group"].as_str().unwrap_or("Other")
            };
            if own == section
                && !(browsing && out.iter().any(|o| same(o, r) && o["section"] == "Recent"))
            {
                let mut r = r.clone();
                r["section"] = json!(section);
                out.push(r);
            }
        }
    }
    (out, empty_state)
}

/// The section of the jump rows an empty query lists first.
pub(super) const JUMP_SECTION: &str = "Tabs";

/// The caption over every command row that is not a tab, a recent run or an advanced one.
pub(super) const ACTION_SECTION: &str = "Actions";

/// The palette row that jumps to a tab: its name, `workspace · path` as the description, and
/// what the row needs to draw itself (the program for the tile, the quick slot for ⌘N). The
/// `keywords` carry the path and program, so a typed query finds a tab by either. It runs
/// `tab.activate`, which also switches to the tab's workspace.
pub(super) fn jump_row(tab: &super::tab_jump::TabEntry) -> Value {
    // A tab elsewhere is named with its workspace, so two tabs called "build" stay distinct.
    let name = if tab.in_active_workspace {
        format!("Go to Tab: {}", tab.title)
    } else {
        format!("Go to Tab: {} ({})", tab.title, tab.workspace)
    };
    let mut row = local_row(
        &name,
        &tab.located(),
        "Tabs",
        json!({"action":"tab.activate","params":{"tab":tab.id}}),
    );
    row["title"] = json!(tab.title);
    row["keywords"] = json!(format!(
        "{} {}",
        tab.directory.as_deref().unwrap_or(""),
        tab.process.as_deref().unwrap_or("")
    ));
    row["tab"] = json!({
        "id": tab.id,
        "workspace": tab.workspace,
        "process": tab.process,
        "slot": tab.quick_slot(),
    });
    row
}

/// The last row of a list that has more to load: choosing it adds the next page.
pub(super) fn more_row(left: usize) -> Value {
    json!({"name": "palette.more", "title": format!("{left} more commands"),
        "description": "Show the next commands in this list.", "more": true, "local": true,
        "section": "More", "available": true, "chips": []})
}

/// Moves `name` to the front of the remembered runs.
pub(super) fn remember(recents: &mut Vec<String>, name: &str) {
    recents.retain(|r| r != name);
    recents.insert(0, name.to_owned());
    recents.truncate(RECENT_KEEP);
}

/// The next selectable row from `from` in `step` (+1 / -1): unavailable rows are skipped, and the
/// selection stays put at either end.
pub(super) fn step_selection(rows: &[Value], from: usize, step: isize) -> usize {
    let mut at = from as isize;
    loop {
        at += step;
        if at < 0 || at as usize >= rows.len() {
            return from;
        }
        if rows[at as usize]["available"] != false {
            return at as usize;
        }
    }
}

/// The first selectable row.
pub(super) fn first_selectable(rows: &[Value]) -> usize {
    rows.iter()
        .position(|r| r["available"] != false)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, group: &str, advanced: bool) -> Value {
        json!({"name":name,"title":name,"group":group,"advanced":advanced,"available":true})
    }

    #[test]
    fn chords_become_key_caps_for_the_platform() {
        assert_eq!(
            chord_labels("ctrl+shift+t", true),
            ["\u{2303}", "\u{21e7}", "T"]
        );
        assert_eq!(chord_labels("ctrl+shift+t", false), ["Ctrl", "Shift", "T"]);
        assert_eq!(chord_labels("ctrl+b c", false), ["Ctrl", "B", "then", "C"]);
        assert_eq!(chord_labels("cmd+enter", true), ["\u{2318}", "\u{21b5}"]);
        assert_eq!(chord_labels("ctrl+tab", false), ["Ctrl", "Tab"]);
    }

    #[test]
    fn a_rebound_key_beats_the_window_default() {
        let result = json!({"id":"tab.create","shortcuts":[
            {"chord":"ctrl+alt+j","params":null,"source":"user"},
            {"chord":"ctrl+shift+t","params":null,"source":"default"}]});
        assert_eq!(
            chips(&result, false, &|_| false, None),
            ["Ctrl", "Alt", "J"]
        );
        let default_only = json!({"id":"tab.create","shortcuts":[
            {"chord":"ctrl+shift+t","params":null,"source":"default"}]});
        assert_eq!(
            chips(&default_only, true, &|_| false, None),
            ["\u{2318}", "T"],
            "the window's own default"
        );
        let none = json!({"id":"zebra.go","shortcuts":[]});
        assert!(chips(&none, true, &|_| false, None).is_empty());
    }

    #[test]
    fn a_default_key_the_person_gave_to_something_else_is_not_shown() {
        let default_only = json!({"id":"tab.create","shortcuts":[]});
        let taken = |chord: &str| chord == "cmd+t";
        assert!(chips(&default_only, true, &taken, None).is_empty());
        assert_eq!(
            chips(&default_only, true, &|_| false, None),
            ["\u{2318}", "T"]
        );
    }

    #[test]
    fn a_split_variant_shows_its_own_key() {
        let result = json!({"id":"pane.split","shortcuts":[],"presentation":{"title":"Split Pane",
            "preset":{"dir":"right"},
            "variants":[{"title":"Split Pane Down","description":"d","preset":{"dir":"down"}}]}});
        let rows = rows_from_search(&result, true, &|_| false);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["chips"], json!(["\u{2318}", "D"]));
        assert_eq!(rows[1]["title"], "Split Pane Down");
        assert_eq!(rows[1]["chips"], json!(["\u{2318}", "\u{21e7}", "D"]));
        assert_eq!(rows[1]["preset"]["dir"], "down");
        assert_ne!(key_of(&rows[0]), key_of(&rows[1]));
        assert_eq!(rows[0]["name"], rows[1]["name"], "both run the same action");
    }

    #[test]
    fn show_advanced_changes_an_empty_query_list_that_would_show_popular() {
        let mut popular = row("a", "Panes", false);
        popular["popular"] = json!(true);
        let rows = vec![popular, row("b", "Tabs", false), row("c", "Panes", true)];
        let (shown, _) = arrange(rows.clone(), "", &[], false);
        assert_eq!(shown.len(), 1);
        let (shown, empty) = arrange(rows, "", &[], true);
        assert!(!empty);
        assert_eq!(shown.len(), 3, "everything, with advanced rows last");
    }

    #[test]
    fn rows_group_in_rank_order_with_advanced_last_and_hidden_by_default() {
        let rows = vec![
            row("a", "Panes", false),
            row("b", "Tabs", false),
            row("c", "Panes", true),
            row("d", "Panes", false),
        ];
        let (shown, _) = arrange(rows.clone(), "x", &[], false);
        let sections: Vec<_> = shown
            .iter()
            .map(|r| r["section"].as_str().unwrap())
            .collect();
        assert_eq!(sections, ["Panes", "Panes", "Tabs"]);
        assert_eq!(shown[1]["name"], "d");
        let (shown, _) = arrange(rows, "x", &[], true);
        let names: Vec<_> = shown.iter().map(|r| r["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["a", "d", "b", "c"]);
        assert_eq!(shown[3]["section"], "Advanced");
    }

    #[test]
    fn recent_comes_first_only_without_a_query_and_is_not_repeated() {
        let rows = vec![row("a", "Panes", false), row("b", "Tabs", false)];
        let recents = vec!["b".to_owned(), "gone".to_owned()];
        let (shown, empty) = arrange(rows.clone(), "", &recents, false);
        assert!(!empty);
        let seen: Vec<_> = shown
            .iter()
            .map(|r| (r["section"].as_str().unwrap(), r["name"].as_str().unwrap()))
            .collect();
        assert_eq!(seen, [("Recent", "b"), ("Panes", "a")]);
        let (shown, _) = arrange(rows, "a", &recents, false);
        assert!(shown.iter().all(|r| r["section"] != "Recent"));
    }

    #[test]
    fn without_history_the_empty_state_offers_popular_commands() {
        let mut popular = row("a", "Panes", false);
        popular["popular"] = json!(true);
        let rows = vec![row("z", "Tabs", false), popular];
        let (shown, empty) = arrange(rows, "", &[], false);
        assert!(empty);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0]["section"], "Popular");
        // A query leaves the empty state at once.
        let (shown, empty) = arrange(vec![row("a", "Panes", false)], "a", &[], false);
        assert!(!empty && shown[0]["section"] == "Panes");
    }

    #[test]
    fn a_jump_row_runs_tab_activate_and_carries_what_it_draws() {
        let tab = super::super::tab_jump::TabEntry {
            id: "t7".into(),
            workspace_id: "w2".into(),
            workspace: "shy-valley".into(),
            in_active_workspace: false,
            index: 0,
            title: "web".into(),
            directory: Some("~/src/api".into()),
            process: Some("node".into()),
            status: None,
        };
        let row = jump_row(&tab);
        assert_eq!(row["title"], "web");
        assert_eq!(row["name"], "Go to Tab: web (shy-valley)");
        assert_eq!(row["description"], "shy-valley \u{b7} ~/src/api");
        assert_eq!(row["run"]["action"], "tab.activate");
        assert_eq!(row["run"]["params"]["tab"], "t7");
        assert_eq!(row["tab"]["process"], "node");
        assert!(
            row["tab"]["slot"].is_null(),
            "no quick slot in another workspace"
        );
        assert!(row["keywords"].as_str().unwrap().contains("node"));
    }

    #[test]
    fn remembering_keeps_the_newest_first_without_repeats() {
        let mut recents = Vec::new();
        for name in ["a", "b", "a"] {
            remember(&mut recents, name);
        }
        assert_eq!(recents, ["a", "b"]);
        for i in 0..20 {
            remember(&mut recents, &format!("n{i}"));
        }
        assert_eq!(recents.len(), RECENT_KEEP);
    }

    #[test]
    fn the_selection_skips_unavailable_rows() {
        let mut off = row("b", "Tabs", false);
        off["available"] = json!(false);
        let rows = vec![row("a", "Panes", false), off, row("c", "Tabs", false)];
        assert_eq!(step_selection(&rows, 0, 1), 2);
        assert_eq!(step_selection(&rows, 2, -1), 0);
        assert_eq!(step_selection(&rows, 2, 1), 2, "stays at the end");
        assert_eq!(first_selectable(&rows), 0);
    }

    #[test]
    fn a_shadowed_shortcut_gets_a_plain_note_and_others_get_none() {
        let conflicts = [
            json!({"chord":"ctrl+w","context":"focus","action":"pane.zoom_toggle",
            "shadows_global":"pane.close"}),
        ];
        assert_eq!(
            shadow_note(&conflicts, "pane.close").as_deref(),
            Some("Its shortcut does something else in focus.")
        );
        assert!(shadow_note(&conflicts, "pane.reopen").is_none());
        assert!(shadow_note(&[], "pane.close").is_none());
    }
}
