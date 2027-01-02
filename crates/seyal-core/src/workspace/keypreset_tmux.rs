//! The prefix style as people who know tmux expect it (I10.7): `%` and `"` split, `d` closes the
//! window and keeps the work, `!` moves the pane to a tab, space changes the layout, `?` lists the
//! keys. New users of the prefix style get this table. Whoever has the style already keeps the
//! keys they have (`keymap::PRESET_PREFIX`) unless they ask for this one (`refresh`).

use super::keymap::Entry;

/// `ctrl+b` stands for the prefix the person chose.
pub(super) const PRESET_TMUX: &[Entry] = &[
    ("global", "ctrl+b c", "tab.create", "null", false),
    ("global", "ctrl+b &", "tab.close", "null", false),
    ("global", "ctrl+b x", "pane.close", "null", false),
    (
        "global",
        "ctrl+b %",
        "pane.split",
        r#"{"dir":"right"}"#,
        false,
    ),
    (
        "global",
        "ctrl+b \"",
        "pane.split",
        r#"{"dir":"down"}"#,
        false,
    ),
    ("global", "ctrl+b z", "pane.zoom", "null", false),
    ("global", "ctrl+b d", "window.close", "null", false),
    ("global", "ctrl+b !", "pane.break_out", "null", false),
    ("global", "ctrl+b space", "layout.choose", "null", false),
    ("global", "ctrl+b ?", "help.keys", "null", false),
    (
        "global",
        "ctrl+b n",
        "tab.navigate",
        r#"{"direction":"next"}"#,
        false,
    ),
    (
        "global",
        "ctrl+b p",
        "tab.navigate",
        r#"{"direction":"previous"}"#,
        false,
    ),
    (
        "global",
        "ctrl+b l",
        "tab.history",
        r#"{"direction":"back"}"#,
        false,
    ),
    (
        "global",
        "ctrl+b o",
        "pane.cycle",
        r#"{"direction":"next","wrap":true}"#,
        false,
    ),
    ("global", "ctrl+b ;", "pane.focus_previous", "null", false),
    (
        "global",
        "ctrl+b left",
        "pane.focus_directional",
        r#"{"direction":"left"}"#,
        false,
    ),
    (
        "global",
        "ctrl+b right",
        "pane.focus_directional",
        r#"{"direction":"right"}"#,
        false,
    ),
    (
        "global",
        "ctrl+b up",
        "pane.focus_directional",
        r#"{"direction":"up"}"#,
        false,
    ),
    (
        "global",
        "ctrl+b down",
        "pane.focus_directional",
        r#"{"direction":"down"}"#,
        false,
    ),
    // Tabs are counted from 1 here, as in the old table: 0 is the last tab.
    (
        "global",
        "ctrl+b 0",
        "tab.select",
        r#"{"last":true}"#,
        false,
    ),
    ("global", "ctrl+b 1", "tab.select", r#"{"index":0}"#, false),
    ("global", "ctrl+b 2", "tab.select", r#"{"index":1}"#, false),
    ("global", "ctrl+b 3", "tab.select", r#"{"index":2}"#, false),
    ("global", "ctrl+b 4", "tab.select", r#"{"index":3}"#, false),
    ("global", "ctrl+b 5", "tab.select", r#"{"index":4}"#, false),
    ("global", "ctrl+b 6", "tab.select", r#"{"index":5}"#, false),
    ("global", "ctrl+b 7", "tab.select", r#"{"index":6}"#, false),
    ("global", "ctrl+b 8", "tab.select", r#"{"index":7}"#, false),
    ("global", "ctrl+b 9", "tab.select", r#"{"index":8}"#, false),
    // Kept from the old table: these two do not clash with a tmux key.
    ("global", "ctrl+b b", "pane.balance", "null", false),
    ("global", "ctrl+b r", "pane.rotate_split", "null", false),
    ("global", "ctrl+b ,", "tab.rename", "null", false),
    ("global", "ctrl+b $", "workspace.rename", "null", false),
    ("global", "ctrl+b [", "copymode.enter", "null", false),
    ("global", "ctrl+b w", "session.search", "null", false),
];
