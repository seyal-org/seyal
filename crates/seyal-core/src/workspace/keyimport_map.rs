//! What a command of a tmux file does in Seyal (I10.3), and which keys a terminal program
//! already uses (I10.4). Both are plain tables: a command without a row is left out with a
//! reason, never guessed.

use serde_json::{Value, json};

pub(crate) enum Mapped {
    Action {
        did: String,
        action: String,
        params: Value,
    },
    Left {
        did: String,
        reason: String,
    },
}

fn act(did: &str, action: &str, params: Value) -> Mapped {
    Mapped::Action {
        did: did.into(),
        action: action.into(),
        params,
    }
}

fn left(did: &str, reason: &str) -> Mapped {
    Mapped::Left {
        did: did.into(),
        reason: reason.into(),
    }
}

/// Flags of one command: the letters given, the values of the flags that take one, and the
/// words that are not flags.
struct Flags {
    on: Vec<char>,
    values: Vec<(char, String)>,
    rest: Vec<String>,
}

impl Flags {
    fn has(&self, f: char) -> bool {
        self.on.contains(&f)
    }
    fn value(&self, f: char) -> Option<&str> {
        self.values
            .iter()
            .find(|(c, _)| *c == f)
            .map(|(_, v)| v.as_str())
    }
}

fn flags(args: &[String], takes: &str) -> Flags {
    let mut f = Flags {
        on: vec![],
        values: vec![],
        rest: vec![],
    };
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        i += 1;
        if a.len() > 1 && a.starts_with('-') && f.rest.is_empty() {
            for c in a.chars().skip(1) {
                if takes.contains(c) {
                    f.values.push((c, args.get(i).cloned().unwrap_or_default()));
                    i += 1;
                } else {
                    f.on.push(c);
                }
            }
        } else {
            f.rest.push(a.clone());
        }
    }
    f
}

/// Whether the command names a window or pane other than the current one (`-t`, `-s`): Seyal
/// would act on the wrong one, so such a key is left out.
fn names_a_target(args: &[String]) -> bool {
    args.iter().any(|a| {
        a == "-t"
            || a == "-s"
            || (a.len() > 2
                && (a.starts_with("-t") || a.starts_with("-s"))
                && a[2..].starts_with(|c: char| ":.%$@+-".contains(c) || c.is_ascii_digit()))
    })
}

const TARGET_WHY: &str = "names another window or pane, and Seyal would act on the wrong one";

fn direction(f: &Flags) -> Option<(&'static str, &'static str)> {
    [
        ('L', ("left", "Pane to the left")),
        ('R', ("right", "Pane to the right")),
        ('U', ("up", "Pane above")),
        ('D', ("down", "Pane below")),
    ]
    .into_iter()
    .find(|(c, _)| f.has(*c))
    .map(|(_, v)| v)
}

/// The command `words[0]` with its arguments. `base_index` is the number the file gives the
/// first window.
pub(crate) fn map_command(words: &[String], base_index: i64) -> Mapped {
    let name = words[0].as_str();
    let args = &words[1..];
    // Commands that act on the current window or pane. An explicit target is left out for them
    // (select-window and select-pane read theirs).
    if matches!(
        name,
        "new-window"
            | "neww"
            | "split-window"
            | "splitw"
            | "kill-pane"
            | "killp"
            | "kill-window"
            | "killw"
            | "next-window"
            | "next"
            | "previous-window"
            | "prev"
            | "last-window"
            | "last"
            | "last-pane"
            | "lastp"
            | "resize-pane"
            | "resizep"
            | "break-pane"
            | "breakp"
            | "copy-mode"
            | "rename-window"
            | "renamew"
            | "next-layout"
            | "nextl"
            | "previous-layout"
            | "prevl"
            | "select-layout"
            | "selectl"
            | "detach-client"
            | "detach"
    ) && names_a_target(args)
    {
        return left(&format!("Runs {name}"), TARGET_WHY);
    }
    match name {
        "new-window" | "neww" => {
            let f = flags(args, "cnFtTe");
            if f.rest.is_empty() {
                act("New window", "tab.create", json!({}))
            } else {
                left("New window running a command", "runs a command")
            }
        }
        "split-window" | "splitw" => {
            let f = flags(args, "cltepF");
            let right = f.has('h');
            let did = if right {
                "Split left and right"
            } else {
                "Split top and bottom"
            };
            if f.rest.is_empty() {
                act(
                    did,
                    "pane.split",
                    json!({"dir": if right {"right"} else {"down"}}),
                )
            } else {
                left(did, "runs a command")
            }
        }
        "kill-pane" | "killp" => {
            if flags(args, "t").has('a') {
                left("Close the other panes", "closes the other panes at once")
            } else {
                act("Close the pane", "pane.close", json!({}))
            }
        }
        "kill-window" | "killw" => {
            if flags(args, "t").has('a') {
                left(
                    "Close the other windows",
                    "closes the other windows at once",
                )
            } else {
                act("Close the window", "tab.close", json!({}))
            }
        }
        "next-window" | "next" => act("Next window", "tab.navigate", json!({"direction": "next"})),
        "previous-window" | "prev" => act(
            "Previous window",
            "tab.navigate",
            json!({"direction": "previous"}),
        ),
        "last-window" | "last" => act(
            "Back to the last window",
            "tab.history",
            json!({"direction": "back"}),
        ),
        "select-window" | "selectw" => select_window(args, base_index),
        "select-pane" | "selectp" => {
            let f = flags(args, "tTP");
            if let Some((d, did)) = direction(&f) {
                act(did, "pane.focus_directional", json!({"direction": d}))
            } else if f.has('l') {
                act("Last pane", "pane.focus_previous", json!({}))
            } else {
                match f.value('t').map(|t| t.trim_start_matches([':', '.'])) {
                    Some("+") => act(
                        "Next pane",
                        "pane.cycle",
                        json!({"direction": "next", "wrap": true}),
                    ),
                    Some("-") => act(
                        "Previous pane",
                        "pane.cycle",
                        json!({"direction": "previous", "wrap": true}),
                    ),
                    _ => left("Pick a pane", "names a pane Seyal cannot pick by key"),
                }
            }
        }
        "last-pane" | "lastp" => act("Last pane", "pane.focus_previous", json!({})),
        "resize-pane" | "resizep" => {
            let f = flags(args, "txy");
            if f.has('Z') {
                act("Zoom the pane", "pane.zoom_toggle", json!({}))
            } else {
                left(
                    "Resize the pane",
                    "Seyal has no key that resizes by a set step",
                )
            }
        }
        "break-pane" | "breakp" => act(
            "Move the pane to its own window",
            "pane.break_out",
            json!({}),
        ),
        "copy-mode" => act("Copy mode", "copymode.enter", json!({})),
        "rename-window" | "renamew" => {
            if flags(args, "t").rest.is_empty() {
                act("Rename the window", "tab.rename", json!({}))
            } else {
                left("Rename the window", "sets a fixed name")
            }
        }
        "next-layout" | "nextl" => act(
            "Next layout",
            "layout.template.cycle",
            json!({"direction": "next"}),
        ),
        "previous-layout" | "prevl" => act(
            "Previous layout",
            "layout.template.cycle",
            json!({"direction": "previous"}),
        ),
        "select-layout" | "selectl" => {
            let f = flags(args, "t");
            match f.rest.first().map(String::as_str) {
                Some(l) if l.starts_with("even-") || l == "tiled" => {
                    act("Even out the panes", "pane.balance", json!({}))
                }
                _ => left(
                    "Change the layout",
                    "a layout Seyal does not have under that name",
                ),
            }
        }
        "detach-client" | "detach" => {
            if flags(args, "tEs").has('a') {
                left(
                    "Detach the other clients",
                    "detaches the other clients, not this window",
                )
            } else {
                act("Detach", "window.close", json!({}))
            }
        }
        "send-prefix" => left(
            "Send the prefix to the program",
            "built in: press the prefix twice",
        ),
        "run-shell" | "run" | "if-shell" | "if" | "pipe-pane" => {
            left("Runs a command", "Seyal does not run it")
        }
        "source-file" | "source" => left("Loads another file", "Seyal does not follow other files"),
        "send-keys" | "send" => left("Types keys", "Seyal does not type for a key"),
        "command-prompt" => left("Asks for a command", "Seyal does not open a command prompt"),
        other => Mapped::Left {
            did: format!("Runs {other}"),
            reason: "Seyal has no key action for it".into(),
        },
    }
}

fn select_window(args: &[String], base_index: i64) -> Mapped {
    let f = flags(args, "t");
    if f.has('n') {
        return act("Next window", "tab.navigate", json!({"direction": "next"}));
    }
    if f.has('p') {
        return act(
            "Previous window",
            "tab.navigate",
            json!({"direction": "previous"}),
        );
    }
    if f.has('l') {
        return act(
            "Back to the last window",
            "tab.history",
            json!({"direction": "back"}),
        );
    }
    let target = f.value('t').unwrap_or("").trim_start_matches([':', '=']);
    match target {
        "+" | "+1" => act("Next window", "tab.navigate", json!({"direction": "next"})),
        "-" | "-1" => act(
            "Previous window",
            "tab.navigate",
            json!({"direction": "previous"}),
        ),
        "^" => act("Go to the first window", "tab.select", json!({"index": 0})),
        "$" => act(
            "Go to the last window in the list",
            "tab.select",
            json!({"last": true}),
        ),
        n => match n.parse::<i64>() {
            Ok(v) if v >= base_index && v - base_index < 64 => act(
                &format!("Go to window {v}"),
                "tab.select",
                json!({"index": v - base_index}),
            ),
            _ => left("Pick a window", "names a window Seyal cannot pick by key"),
        },
    }
}

/// The default of the `keys.terminal_keys` setting: keys that programs in the terminal already
/// use (common line editing), each as `chord=what it does`, separated by `;`. A key of a file
/// that is pressed alone and is in this list is shown as "in use" and is bound only when the
/// person says so. A person adds or removes entries in the setting.
pub(crate) const DEFAULT_TERMINAL_KEYS: &str = "alt+left=Moves one word; alt+right=Moves one word; alt+b=Moves one word back; alt+f=Moves one word forward; alt+d=Deletes a word; alt+backspace=Deletes a word; ctrl+left=Moves one word; ctrl+right=Moves one word; ctrl+a=Goes to the start of the line; ctrl+b=Moves one character back; ctrl+c=Stops the program; ctrl+d=Ends the input; ctrl+e=Goes to the end of the line; ctrl+f=Moves one character forward; ctrl+k=Deletes to the end of the line; ctrl+l=Clears the screen; ctrl+n=Next in history; ctrl+p=Previous in history; ctrl+r=Searches the history; ctrl+u=Deletes to the start of the line; ctrl+w=Deletes a word; ctrl+z=Pauses the program";

/// What `chord` does for a program in the terminal, per the `keys.terminal_keys` setting.
pub(crate) fn terminal_use(setting: &str, chord: &str) -> Option<String> {
    setting.split(';').find_map(|entry| {
        let (c, note) = entry
            .split_once('=')
            .unwrap_or((entry, "Used by programs in the terminal"));
        let c = super::keys::normalize_in("global", c.trim()).ok()?;
        (c == chord).then(|| note.trim().to_string())
    })
}

/// What a key will do, in the words a person uses for it. The same words are used for a key
/// already bound ("Already runs ..."). An action without words here keeps its general title.
pub(crate) fn describe(action: &str, params: &Value) -> Option<String> {
    let dir = params["dir"]
        .as_str()
        .or_else(|| params["direction"].as_str());
    Some(
        match (action, dir) {
            ("tab.create", _) => "New tab",
            ("pane.split", Some("right")) => "Split right",
            ("pane.split", Some("down")) => "Split down",
            ("pane.close", _) => "Close the pane",
            ("tab.close", _) => "Close the tab",
            ("pane.zoom" | "pane.zoom_toggle", _) => "Make the pane large",
            ("pane.focus_directional", Some("left")) => "Pane to the left",
            ("pane.focus_directional", Some("right")) => "Pane to the right",
            ("pane.focus_directional", Some("up")) => "Pane above",
            ("pane.focus_directional", Some("down")) => "Pane below",
            ("pane.cycle", Some("previous")) => "Previous pane",
            ("pane.cycle", _) => "Next pane",
            ("pane.focus_previous", _) => "Back to the last pane",
            ("tab.navigate", Some("previous")) => "Previous tab",
            ("tab.navigate", _) => "Next tab",
            ("tab.history", _) => "Back to the last tab you were on",
            ("tab.select", _) if params["last"] == true => "Last tab in the list",
            ("tab.select", _) => {
                return params["index"].as_u64().map(|i| format!("Tab {}", i + 1));
            }
            ("pane.break_out", _) => "Move the pane to a tab of its own",
            ("window.close", _) => "Close the window, work goes on",
            ("help.keys", _) => "List the keys",
            ("layout.choose", _) => "Choose a layout",
            ("layout.template.cycle", _) => "Next saved layout",
            ("copymode.enter", _) => "Copy mode",
            ("tab.rename", _) => "Rename the tab",
            ("workspace.rename", _) => "Rename the workspace",
            ("session.search", _) => "Search the terminal",
            ("pane.balance", _) => "Even out the panes",
            ("pane.rotate_split", _) => "Rotate the split",
            _ => return None,
        }
        .to_owned(),
    )
}
