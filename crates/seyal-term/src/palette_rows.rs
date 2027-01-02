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
/// Rows under "Favorites": as many as Core lets the list hold.
pub(super) const FAVORITE_ROWS: usize = 20;
/// `palette.favorite_key` until Core's value arrives with the first search.
pub(super) const DEFAULT_FAVORITE_KEY: &str = "ctrl+d";
/// `palette.actions_key` when none is set: Command+K on macOS, Ctrl+K elsewhere.
pub(super) const DEFAULT_ACTIONS_KEY_MAC: &str = "cmd+k";
pub(super) const DEFAULT_ACTIONS_KEY: &str = "ctrl+k";
pub(super) const THEME_FILE_ROW: &str = "theme.import#Import Terminal Theme File…";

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
            "enter" | "return" => Key::Enter,
            "left" => Key::Left,
            "right" => Key::Right,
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
        Key::Enter => "enter".into(),
        Key::Left => "left".into(),
        Key::Right => "right".into(),
        Key::F11 => "f11".into(),
    });
    parts.join("+")
}

/// Whether a step cannot be matched or is taken before the user's binding is consulted.
pub(super) fn unavailable_binding(mac: bool, chord: &str) -> bool {
    chord.split(' ').enumerate().any(|(index, step)| {
        let key = step.rsplit_once('+').map_or(step, |(_, key)| key);
        (key.chars().count() != 1 && super::commands::named_binding_key(key).is_none())
            || (index > 0 && key == "escape")
            || step_taken_before_bindings(mac, step)
    })
}

fn step_taken_before_bindings(mac: bool, step: &str) -> bool {
    use keys::window::{Named, Press, WindowChord};
    if keys::window::system_takes(mac, step) {
        return true;
    }
    // Backspace has a conditional shortcut. It runs only when a popup is visible.
    if let Some((mods, key)) = super::commands::parse_chord(step) {
        let keys::Key::Char(letter) = key else {
            return false;
        };
        let text = letter.to_string();
        let press = Press::Text(&text);
        return keys::window::quit(mac, mods, Some(key))
            || keys::window::clipboard(mac, mods, press).is_some()
            || keys::window::window_chord(mac, mods, press).is_some();
    }
    if let Some(prefix) = step.strip_suffix("backspace")
        && let Some((mods, _)) = super::commands::parse_chord(&format!("{prefix}a"))
    {
        return keys::window::window_chord(mac, mods, Press::Named(Named::Backspace))
            == Some(WindowChord::DismissPopup);
    }
    false
}

/// Resolve a displayed chord with the same precedence as window dispatch.
pub(super) fn effective_key<'a>(
    mut custom: impl Iterator<Item = &'a str>,
    default: Option<(Mods, Key)>,
    claimed: &dyn Fn(&str) -> bool,
    legacy: Option<&str>,
) -> Option<String> {
    custom
        .find(|chord| !chord.is_empty())
        .map(str::to_owned)
        .or_else(|| match default {
            Some((mods, key)) => {
                let chord = chord_string(mods, key);
                (!claimed(&chord)).then_some(chord)
            }
            None => legacy.filter(|chord| !claimed(chord)).map(str::to_owned),
        })
}

/// The key caps shown for a command in the palette.
pub(super) fn chips(
    result: &Value,
    mac: bool,
    claimed: &dyn Fn(&str) -> bool,
    variant: Option<&str>,
) -> Vec<String> {
    let id = result["id"].as_str().unwrap_or("");
    let all = result["shortcuts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| match variant {
            Some(value) => ["dir", "direction", "view", "panel", "step", "mode"]
                .iter()
                .any(|key| s["params"][key] == value),
            None => s["params"].is_null() || s["params"].as_object().is_some_and(|p| p.is_empty()),
        });
    effective_key(
        all.clone()
            .filter(|s| s["source"] != "default")
            .filter_map(|s| s["chord"].as_str())
            .filter(|chord| !unavailable_binding(mac, chord)),
        keys::default_chord(mac, id, variant),
        claimed,
        all.filter(|s| s["source"] == "default")
            .find_map(|s| s["chord"].as_str()),
    )
    .map_or_else(Vec::new, |c| chord_labels(&c, mac))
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
    rows_from_search_preserving(result, mac, claimed, &|_| false)
}

pub(super) fn rows_from_search_preserving(
    result: &Value,
    mac: bool,
    claimed: &dyn Fn(&str) -> bool,
    saved: &dyn Fn(&str) -> bool,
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
    // What tells a row's default key apart: a split's direction, the view `connections.show` opens.
    let dir_of = |preset: &Value| {
        preset["dir"]
            .as_str()
            .or(preset["view"].as_str())
            .or(preset["direction"].as_str())
            .or(preset["panel"].as_str())
            .or(preset["step"].as_str())
            .or(preset["mode"].as_str())
            .map(str::to_owned)
    };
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
        if matches!(
            v["key"].as_str(),
            Some("workspace.defaults#Workspace Colour…" | THEME_FILE_ROW)
        ) {
            // These shipped variants add controls. Preserve the person's action preset here
            // while leaving existing variants' established presets alone.
            let mut preset = main_preset.as_object().cloned().unwrap_or_default();
            preset.extend(variant["preset"].as_object().cloned().unwrap_or_default());
            v["preset"] = Value::Object(preset);
        }
        if v["key"] == THEME_FILE_ROW && !super::form_build::default_flow(&v) {
            continue;
        }
        v["popular"] = json!(false);
        v["chips"] = json!(chips(
            result,
            mac,
            claimed,
            dir_of(&variant["preset"]).as_deref()
        ));
        out.push(v);
    }
    if let Some(destination) = shown["palette_destination"].as_str() {
        for row in out.iter_mut().filter(|row| !saved(key_of(row))) {
            row["palette_destination"] = json!(destination);
            row["description"] = json!(format!("Moved to {destination}."));
            if row["available"] != false {
                row["reason"] = row["description"].clone();
                row["available"] = json!(shown["settings_home"].is_string());
            }
            row["settings_home"] = shown["settings_home"].clone();
            // A notice that is not about a Settings page leads to the command or the key list
            // that took its place: Return opens it.
            if let Some(leads) = notice_leads(result["id"].as_str().unwrap_or("")) {
                row["leads_to"] = json!(leads);
                row["available"] = json!(true);
                row["reason"] = row["description"].clone();
            }
            row["chips"] = json!([]);
        }
    }
    out
}

/// Where Return on a search notice goes, for the notices whose home is not a Settings page.
fn notice_leads(action: &str) -> Option<&'static str> {
    match action {
        // Trying themes while you move is the chooser of `theme.apply`.
        "theme.preview" => Some("theme.apply"),
        // The swap is a drag, and a key; the key list shows the key.
        "pane.swap" => Some("shortcuts"),
        _ => None,
    }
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

/// The key a row is kept under in `palette.favorites`: only a Core action row (or a variant of
/// one) can be a favorite, never a tab, the "more commands" row or a row only this window runs.
pub(super) fn favorite_key(row: &Value) -> Option<&str> {
    if row["tab"].is_object()
        || row["more"] == true
        || row.get("run").is_some()
        || row["palette_destination"].is_string()
    {
        return None;
    }
    Some(key_of(row)).filter(|k| !k.is_empty())
}

pub(super) const RECORDING_TOGGLE: &str = "capture.toggle";

pub(super) fn recording_toggle() -> Value {
    let mut row = local_row(
        "Record Pane",
        "Start or stop recording this pane’s output.",
        "Terminal",
        Value::Null,
    );
    row["name"] = json!(RECORDING_TOGGLE);
    row["advanced"] = json!(true);
    row
}

pub(super) fn recording_state(row: &mut Value, session: Option<&str>, captures: &Value) {
    let Some(session) = session else {
        row["available"] = json!(false);
        row["reason"] = json!("open a terminal to record");
        return;
    };
    match recording_action(session, captures) {
        Some("capture.stop") => {
            row["description"] = json!("Stop recording this pane’s output.");
            row["badge"] = json!("Recording");
            row["recording_session"] = json!(session);
        }
        Some(_) => {
            row["description"] = json!("Start recording this pane’s output.");
        }
        _ => {
            row["available"] = json!(false);
            row["reason"] = json!("couldn’t read recording status");
        }
    }
}

pub(super) fn recording_action(session: &str, captures: &Value) -> Option<&'static str> {
    let captures = captures.as_array()?;
    Some(
        if captures.iter().any(|capture| capture["session"] == session) {
            "capture.stop"
        } else {
            "capture.start"
        },
    )
}

/// The ids in the `palette.favorites` setting, in order, without blanks or repeats.
pub(super) fn parse_favorites(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in text.split(',').map(str::trim).filter(|x| !x.is_empty()) {
        if !out.iter().any(|o| o == id) {
            out.push(id.to_owned());
        }
    }
    out.truncate(FAVORITE_ROWS);
    out
}

/// `favorites` with `key` taken out when it is there, else added at the end. None when the list
/// is already full.
pub(super) fn toggle_favorite(favorites: &[String], key: &str) -> Option<Vec<String>> {
    if favorites.iter().any(|f| f == key) {
        return Some(favorites.iter().filter(|f| *f != key).cloned().collect());
    }
    if favorites.len() >= FAVORITE_ROWS {
        return None;
    }
    let mut out = favorites.to_vec();
    out.push(key.to_owned());
    Some(out)
}

fn same(a: &Value, b: &Value) -> bool {
    key_of(a) == key_of(b)
}

/// Orders rows for display and sets each row's `section`: with no query, Favorites (in the
/// person's order, advanced ones too) and then Recent; then groups in the order Core ranked them,
/// primary rows before advanced ones. In search, title matches lead without changing the
/// relative order of either the title matches or the remaining rows.
/// With no query, no favorites and no history the list is the popular starting points instead
/// (`empty_state` is true).
pub(super) fn arrange(
    mut rows: Vec<Value>,
    query: &str,
    recents: &[String],
    favorites: &[String],
    show_advanced: bool,
) -> (Vec<Value>, bool) {
    let browsing = query.trim().is_empty();
    let mut out: Vec<Value> = Vec::new();
    if browsing {
        for name in favorites.iter().take(FAVORITE_ROWS) {
            if let Some(r) = rows.iter().find(|r| favorite_key(r) == Some(name.as_str()))
                && !out.iter().any(|o| same(o, r))
            {
                let mut r = r.clone();
                r["section"] = json!("Favorites");
                out.push(r);
            }
        }
    }
    let mut empty_state = false;
    if browsing {
        let recent: Vec<Value> = recents
            .iter()
            .filter_map(|name| rows.iter().find(|r| key_of(r) == name.as_str()))
            .filter(|r| !out.iter().any(|o| same(o, r)))
            .take(RECENT_ROWS)
            .cloned()
            .collect();
        if recent.is_empty() && out.is_empty() && !show_advanced {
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
    if !show_advanced {
        rows.retain(|r| r["advanced"] != true);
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
            if own == section && !(browsing && out.iter().any(|o| same(o, r))) {
                let mut r = r.clone();
                r["section"] = json!(section);
                out.push(r);
            }
        }
    }
    if !browsing {
        // Grouping can move a weak result ahead of a title match in another section. Promote
        // title matches across the finished list, including variants and window-only rows.
        let query = super::palette::normalize(query);
        let words: Vec<_> = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect();
        if !words.is_empty() {
            out.sort_by_cached_key(|row| {
                let title = super::palette::normalize(row["title"].as_str().unwrap_or(""));
                let title_words = || title.split(|c: char| !c.is_alphanumeric());
                let fallback = !words
                    .iter()
                    .all(|word| title_words().any(|part| part.starts_with(word)));
                // Preserve the service's Undo and close recovery order across sections,
                // including when the window is connected to an older service.
                let undo_order = match (query.as_str(), row["name"].as_str()) {
                    ("undo", Some("edit.undo")) => 0,
                    ("undo", Some("closed.reopen_last")) => 1,
                    ("undo", Some("closed.list")) => 2,
                    _ => 3,
                };
                (undo_order, fallback)
            });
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
    // Nothing is selected: the first arrow chooses an end.
    if from >= rows.len() && !rows.is_empty() {
        let open = |r: &Value| r["available"] != false;
        let found = if step > 0 {
            rows.iter().position(open)
        } else {
            rows.iter().rposition(open)
        };
        return found.unwrap_or(from);
    }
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

    #[test]
    fn record_pane_uses_only_the_focused_sessions_recording_state() {
        let captures = json!([{"session":"first"},{"session":"second"}]);
        let mut active = recording_toggle();
        recording_state(&mut active, Some("second"), &captures);
        assert_eq!(active["recording_session"], "second");
        assert_eq!(active["badge"], "Recording");
        let mut idle = recording_toggle();
        recording_state(&mut idle, Some("third"), &captures);
        assert!(idle["recording_session"].is_null());
        assert_eq!(idle["description"], "Start recording this pane’s output.");
        recording_state(&mut idle, Some("third"), &Value::Null);
        assert_eq!(idle["available"], false);
    }

    #[test]
    fn p20c_hides_theme_file_when_the_original_form_is_configured() {
        let rows = |presentation| {
            rows_from_search_preserving(
                &json!({"id":"theme.import","presentation":presentation}),
                true,
                &|_| false,
                &|_| true,
            )
        };
        let mut presentation = json!({"variants":[{"title":"Import Terminal Theme File…"}]});
        assert_eq!(rows(presentation.clone()).len(), 2);
        presentation["preset"] = json!({"save":true,"name":"Ocean"});
        let shown = rows(presentation.clone());
        assert_eq!(shown.len(), 1, "{shown:?}");
        assert_eq!(shown[0]["preset"], presentation["preset"]);
        presentation["preset"] = Value::Null;
        presentation["form"] = json!("ask");
        assert_eq!(rows(presentation).len(), 1);
    }

    #[test]
    fn p20c_moved_row_keeps_the_core_denial() {
        let result = json!({"id":"layout.scheme.set","available":false,
            "unavailable_code":"outside_grant","unavailable_reason":"this grant cannot change the split style",
            "presentation":{"palette_destination":"Settings › Workspaces › Splits",
                "settings_home":"workspaces:Splits"}});
        let rows = rows_from_search_preserving(&result, true, &|_| false, &|_| false);
        assert_eq!(rows[0]["available"], false);
        assert_eq!(rows[0]["reason"], result["unavailable_reason"]);
        assert_eq!(rows[0]["code"], result["unavailable_code"]);
    }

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
    fn p08_palette_shows_the_new_keys_and_hides_a_claimed_undo_key() {
        use crate::app::kit::join_labels;

        for (action, mac, shown) in [
            ("edit.undo", true, "⌘Z"),
            ("edit.redo", true, "⇧⌘Z"),
            ("pane.zoom_toggle", true, "⇧⌘↵"),
            ("closed.reopen_last", true, "⇧⌘T"),
            ("tab.broadcast", true, "⌥⌘I"),
            ("edit.undo", false, "Ctrl+Shift+Z"),
            ("pane.zoom_toggle", false, ""),
            ("closed.reopen_last", false, "Ctrl+Alt+Shift+T"),
        ] {
            let row = json!({"id":action});
            assert_eq!(join_labels(&chips(&row, mac, &|_| false, None), mac), shown);
        }
        let undo = json!({"id":"edit.undo"});
        assert!(chips(&undo, true, &|chord| chord == "cmd+z", None).is_empty());
    }

    #[test]
    fn a_split_variant_shows_its_own_key() {
        let result = json!({"id":"pane.split","shortcuts":[],"presentation":{"title":"Split Pane",
            "preset":{"dir":"right","pane":"p1"},
            "variants":[{"title":"Split Pane Down","description":"d","preset":{"dir":"down"}}]}});
        let rows = rows_from_search(&result, true, &|_| false);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["chips"], json!(["\u{2318}", "D"]));
        assert_eq!(rows[1]["title"], "Split Pane Down");
        assert_eq!(rows[1]["chips"], json!(["\u{2318}", "\u{21e7}", "D"]));
        assert_eq!(rows[1]["preset"]["dir"], "down");
        assert!(rows[1]["preset"]["pane"].is_null());
        assert_ne!(key_of(&rows[0]), key_of(&rows[1]));
        assert_eq!(rows[0]["name"], rows[1]["name"], "both run the same action");
    }

    #[test]
    fn show_advanced_changes_an_empty_query_list_that_would_show_popular() {
        let mut popular = row("a", "Panes", false);
        popular["popular"] = json!(true);
        let rows = vec![popular, row("b", "Tabs", false), row("c", "Panes", true)];
        let (shown, _) = arrange(rows.clone(), "", &[], &[], false);
        assert_eq!(shown.len(), 1);
        let (shown, empty) = arrange(rows, "", &[], &[], true);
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
        let (shown, _) = arrange(rows.clone(), "x", &[], &[], false);
        let sections: Vec<_> = shown
            .iter()
            .map(|r| r["section"].as_str().unwrap())
            .collect();
        assert_eq!(sections, ["Panes", "Panes", "Tabs"]);
        assert_eq!(shown[1]["name"], "d");
        let (shown, _) = arrange(rows, "x", &[], &[], true);
        let names: Vec<_> = shown.iter().map(|r| r["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["a", "d", "b", "c"]);
        assert_eq!(shown[3]["section"], "Advanced");
    }

    #[test]
    fn title_words_lead_across_sections_and_keep_the_grouped_order() {
        let mut description_match = row("Open Layout", "Panes", false);
        description_match["description"] = json!("Rename a pane.");
        let mut alias_match = row("Retitle", "Help", false);
        alias_match["keywords"] = json!("rename pane");
        let rows = vec![
            row("Rename Pane…", "Panes", false),
            description_match,
            alias_match,
            row("Rename Current Pane", "Help", false),
            row("Pane: Rename Group…", "Connections", true),
            row("Rearrange Pane", "Panes", true),
        ];
        let (shown, _) = arrange(rows, "pane rena...", &[], &[], true);
        assert_eq!(
            sections(&shown),
            [
                ("Panes", "Rename Pane…"),
                ("Help", "Rename Current Pane"),
                ("Advanced", "Pane: Rename Group…"),
                ("Panes", "Open Layout"),
                ("Help", "Retitle"),
                ("Advanced", "Rearrange Pane"),
            ]
        );
    }

    #[test]
    fn recent_comes_first_only_without_a_query_and_is_not_repeated() {
        let rows = vec![row("a", "Panes", false), row("b", "Tabs", false)];
        let recents = vec!["b".to_owned(), "gone".to_owned()];
        let (shown, empty) = arrange(rows.clone(), "", &recents, &[], false);
        assert!(!empty);
        let seen: Vec<_> = shown
            .iter()
            .map(|r| (r["section"].as_str().unwrap(), r["name"].as_str().unwrap()))
            .collect();
        assert_eq!(seen, [("Recent", "b"), ("Panes", "a")]);
        let (shown, _) = arrange(rows, "a", &recents, &[], false);
        assert!(shown.iter().all(|r| r["section"] != "Recent"));
    }

    fn sections(shown: &[Value]) -> Vec<(&str, &str)> {
        shown
            .iter()
            .map(|r| (r["section"].as_str().unwrap(), r["name"].as_str().unwrap()))
            .collect()
    }

    #[test]
    fn favorites_come_first_in_their_order_above_recent_without_repeats() {
        let mut popular = row("p", "Panes", false);
        popular["popular"] = json!(true);
        let rows = vec![
            row("a", "Panes", false),
            row("b", "Tabs", false),
            row("adv", "Agents", true),
            popular,
        ];
        let favorites = vec!["adv".to_owned(), "gone".to_owned(), "b".to_owned()];
        let recents = vec!["b".to_owned(), "a".to_owned()];
        let (shown, empty) = arrange(rows.clone(), "", &recents, &favorites, false);
        assert!(!empty, "favorites end the popular empty state");
        assert_eq!(
            sections(&shown),
            [
                ("Favorites", "adv"),
                ("Favorites", "b"),
                ("Recent", "a"),
                ("Panes", "p"),
            ],
            "an advanced favorite is listed, an unknown one skipped, none twice"
        );
        // Favorites alone (no history) still replace the popular list.
        let (shown, empty) = arrange(rows.clone(), "", &[], &favorites[2..], false);
        assert!(!empty);
        assert_eq!(shown[0], {
            let mut b = row("b", "Tabs", false);
            b["section"] = json!("Favorites");
            b
        });
        assert!(shown.iter().filter(|r| r["name"] == "b").count() == 1);
        // A query lists matches by group, with no Favorites section.
        let (shown, _) = arrange(rows, "a", &recents, &favorites, false);
        assert!(shown.iter().all(|r| r["section"] != "Favorites"));
        assert!(shown.iter().all(|r| r["name"] != "adv"));
    }

    #[test]
    fn favorites_are_bounded_parsed_and_toggled() {
        let many: Vec<String> = (0..30).map(|i| format!("n{i}")).collect();
        let rows: Vec<Value> = many.iter().map(|n| row(n, "Panes", false)).collect();
        let (shown, _) = arrange(rows, "", &[], &many, false);
        let listed = shown.iter().filter(|r| r["section"] == "Favorites").count();
        assert_eq!(listed, FAVORITE_ROWS);
        assert_eq!(
            parse_favorites(" a, ,b,a, c#Two Words "),
            ["a", "b", "c#Two Words"]
        );
        assert_eq!(parse_favorites(&many.join(",")).len(), FAVORITE_ROWS);
        let one = toggle_favorite(&[], "a").unwrap();
        assert_eq!(one, ["a"]);
        assert!(toggle_favorite(&one, "a").unwrap().is_empty());
        let full = parse_favorites(&many.join(","));
        assert!(
            toggle_favorite(&full, "new").is_none(),
            "a full list refuses"
        );
        assert_eq!(
            toggle_favorite(&full, "n0").unwrap().len(),
            FAVORITE_ROWS - 1
        );
    }

    #[test]
    fn only_core_action_rows_can_be_favorites() {
        assert_eq!(favorite_key(&row("a", "Panes", false)), Some("a"));
        let mut variant = row("pane.split", "Panes", false);
        variant["key"] = json!("pane.split#Split Down");
        assert_eq!(favorite_key(&variant), Some("pane.split#Split Down"));
        assert_eq!(favorite_key(&settings_row()), None);
        assert_eq!(favorite_key(&more_row(3)), None);
        let mut tab = row("t1", "Tabs", false);
        tab["tab"] = json!({"id": "t1"});
        assert_eq!(favorite_key(&tab), None);
    }

    #[test]
    fn without_history_the_empty_state_offers_popular_commands() {
        let mut popular = row("a", "Panes", false);
        popular["popular"] = json!(true);
        let rows = vec![row("z", "Tabs", false), popular];
        let (shown, empty) = arrange(rows, "", &[], &[], false);
        assert!(empty);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0]["section"], "Popular");
        // A query leaves the empty state at once.
        let (shown, empty) = arrange(vec![row("a", "Panes", false)], "a", &[], &[], false);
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

    /// A default chord as the inventory writes it: macOS symbols, or Ctrl+Alt+Shift+Key.
    fn written(mac: bool, (mods, key): (Mods, Key)) -> String {
        let key = match key {
            Key::Char(c) => c.to_ascii_uppercase().to_string(),
            Key::Enter if mac => "↵".to_owned(),
            Key::Up if mac => "↑".to_owned(),
            Key::Down if mac => "↓".to_owned(),
            other => format!("{other:?}"),
        };
        if mac {
            let mut out = String::new();
            for (on, sym) in [
                (mods.ctrl, "\u{2303}"),
                (mods.alt, "\u{2325}"),
                (mods.shift, "\u{21e7}"),
                (mods.logo, "\u{2318}"),
            ] {
                if on {
                    out.push_str(sym);
                }
            }
            out + &key
        } else {
            let mut parts: Vec<String> = [
                (mods.ctrl, "Ctrl"),
                (mods.alt, "Alt"),
                (mods.shift, "Shift"),
                (mods.logo, "Super"),
            ]
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, n)| (*n).to_owned())
            .collect();
            parts.push(key);
            parts.join("+")
        }
    }

    /// The inventory's "Default shortcut" column is the window's default table on both platforms
    /// (#145), so a changed default fails here until the doc says so.
    #[test]
    fn the_inventory_shortcuts_are_the_default_keys() {
        const INVENTORY: &str = include_str!("../../../docs/design/palette-and-decisions.md");
        let table = INVENTORY
            .split("## Palette entries")
            .nth(1)
            .and_then(|rest| rest.split("\n## ").next())
            .unwrap();
        let mut checked = 0;
        for line in table.lines() {
            let cells: Vec<&str> = line.trim().trim_matches('|').split(" | ").collect();
            let Some(id) = cells
                .last()
                .and_then(|c| c.trim().strip_prefix('`')?.strip_suffix('`'))
            else {
                continue;
            };
            let (action, variant) = id.split_once('#').map_or((id, None), |(a, v)| (a, Some(v)));
            // The split's two rows are told apart by their direction, the two Connections rows
            // by the view they open.
            let dir = match (action, variant.is_some()) {
                ("pane.split", down) => Some(if down { "down" } else { "right" }),
                ("connections.show", manage) => Some(if manage { "manage" } else { "quick" }),
                ("session.prompt_jump", true) => match variant {
                    Some("Previous Prompt") => Some("previous"),
                    Some("Next Prompt") => Some("next"),
                    _ => None,
                },
                _ => None,
            };
            let on = |mac: bool| keys::default_chord(mac, action, dir).map(|c| written(mac, c));
            let want = match (on(true), on(false)) {
                (None, None) => "\u{2014}".to_owned(),
                (m, o) => format!(
                    "{} / {}",
                    m.unwrap_or_else(|| "none".into()),
                    o.unwrap_or_else(|| "none".into())
                ),
            };
            assert_eq!(cells[3].trim(), want, "shortcut of {id}");
            checked += 1;
        }
        assert!(checked > 40, "the table was read: {checked} rows");
    }
}

#[cfg(test)]
#[test]
fn p08b_shortcut_surfaces_do_not_embed_chords() {
    for (name, source) in [
        ("pane controls", include_str!("chrome.rs")),
        ("pane tooltips", include_str!("app/compose.rs")),
        ("close toast", include_str!("app/pane_close_flow.rs")),
        ("native menu", include_str!("menu_model.rs")),
        ("notice jump hint", include_str!("notices.rs")),
        ("toolbar hints", include_str!("app/hints.rs")),
    ] {
        for line in source
            .lines()
            .take_while(|line| !line.starts_with("#[cfg(test)]"))
        {
            let code = line.split("//").next().unwrap_or("");
            assert!(
                !["⌘", "⌥", "⇧", "Ctrl+Shift+", "Cmd+"]
                    .iter()
                    .any(|key| code.contains(key)),
                "{name} embeds a key: {line}"
            );
        }
    }
}
